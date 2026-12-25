//! Single-tab renderer over length-prefixed stdin/stdout. A host owns I/O and
//! supplies document bytes. Only built-in, immutable pages may execute scripts.
use serde_json::{json, Value};
use std::io::{self, Read, Write};
#[cfg(target_os = "macos")]
mod sandbox;
use webly_browser::{address_of, bundled, web_search_url, Action, History, Page, ABOUT, HOME};

/// The host accepts frames up to this size.
const MAX_FRAME: usize = 128 << 20;

fn receive(input: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let n = u32::from_le_bytes(size) as usize;
    if n > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; n];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}
fn send(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    out.write_all(&(bytes.len() as u32).to_le_bytes())?;
    out.write_all(bytes)
}
/// Puts what a click or key asks for into the reply. Returns the body of a form to post.
fn answer(action: Action, reply: &mut Value) -> Vec<u8> {
    reply["next"] = Value::Null;
    match action {
        Action::None => {}
        Action::Open(url) => reply["next"] = json!(url),
        Action::Submit(form) => match form.body {
            Some(body) => {
                reply["submit"] = json!(form.url);
                return body.into_bytes();
            }
            None => reply["next"] = json!(form.url),
        },
        Action::Choose { items, selected, rect } => {
            reply["menu"] = json!({"items": items, "selected": selected, "rect": rect})
        }
        Action::Say(message) => reply["message"] = json!(message),
        Action::Leave => reply["leave"] = json!(true),
    }
    Vec::new()
}
fn run(input: &mut impl Read, out: &mut impl Write) -> io::Result<()> {
    let mut history = History::default();
    let mut page = Page::new(HOME, "", 1, 1);
    let mut text = page.text_map();
    let mut viewport = (1, 1);
    let mut restore = None;
    let mut anchor: Option<String> = None;
    let mut restored = false;
    loop {
        let q: Value = serde_json::from_slice(&receive(input, 65536)?)?;
        let op = q["op"].as_str().unwrap_or("");
        let body = receive(input, 8 << 20)?;
        let u = q["url"].as_str().unwrap_or("");
        let w = q["w"].as_u64().unwrap_or(1).clamp(1, 4096) as usize;
        let h = q["h"].as_u64().unwrap_or(1).clamp(1, 4096) as usize;
        // Device pixels per CSS pixel. Fall back to one when a frame would be too large.
        let scale = q["scale"].as_u64().unwrap_or(1).clamp(1, 3) as usize;
        let scale = if w * h * scale * scale * 4 <= MAX_FRAME { scale } else { 1 };
        let mut reply = json!({});
        let mut paint = false;
        let mut reflow = false;
        let mut selection_changed = false;
        let mut payload = Vec::new();
        match op {
            "resolve" => {
                let target = match u.trim() {
                    "" | "webly://home" | "webly://home/" => HOME.into(),
                    "webly://about" | "webly://about/" => ABOUT.into(),
                    other if other.contains("://") => other.into(),
                    other => address_of(other).unwrap_or_else(|| web_search_url(other)),
                };
                reply["next"] = json!(target);
            }
            "relative" => {
                let by = q["by"].as_i64().unwrap_or(0) as isize;
                reply["next"] = json!(history.relative(by));
                reply["posted"] = json!(history.posted(by));
            }
            // A new renderer takes over the history of one that stopped.
            "restore" => {
                let saved: Value = serde_json::from_slice(&body)?;
                let entries = saved["entries"].as_array().into_iter().flatten();
                let entries = entries
                    .filter_map(|e| Some((e[0].as_str()?.into(), e[1].as_i64()? as i32, e[2] == true)))
                    .collect();
                history = History::restored(entries, saved["cursor"].as_u64().unwrap_or(0) as usize);
                if let Some(y) = q["scroll"].as_i64() {
                    history.save_scroll(y as i32);
                }
                restored = true;
            }
            "load" => {
                // The entry already has its position when no page has been shown yet.
                if !std::mem::take(&mut restored) {
                    history.save_scroll(page.scroll);
                }
                page = if let Some(html) = bundled(u) {
                    let mut p = Page::new(u, html, w, h);
                    p.run_trusted(|| 0.);
                    p
                } else if let Some(kind) = q["unsupported"].as_str() {
                    webly_browser::preview::unsupported(u, kind, w, h)
                } else {
                    let mut html = webly_browser::decode(&body);
                    webly_browser::reading::adapt_html(&mut html, u, false, true);
                    Page::static_page(u, &html, w, h)
                };
                let delta = q["by"].as_i64().map(|n| n as isize);
                history.commit_answer(u.into(), delta, q["posted"] == true);
                restore = delta.map(|_| history.scroll());
                let (entries, cursor) = history.snapshot(512 << 10);
                reply["history"] = json!({"entries": entries, "cursor": cursor});
                anchor = u
                    .split_once('#')
                    .map(|(_, fragment)| fragment)
                    .or_else(|| q["initialAnchor"].as_str())
                    .or_else(|| webly_browser::reading::article_anchor(u))
                    .map(str::to_owned);
                reflow = true;
                reply["resources"] = json!(page
                    .resources()
                    .into_iter()
                    .map(|(url, image)| json!({"url":url,"image":image}))
                    .collect::<Vec<_>>());
                paint = true;
            }
            "css" => {
                page.add_css(u.into(), webly_browser::decode(&body));
            }
            "image" => {
                page.add_rgba(u.into(), w, h, body);
            }
            "draw" => paint = true,
            "select" => {
                anchor = None;
                restore = None;
                let coord = |key: &str| q[key].as_f64().unwrap_or(0.).round() as i32;
                match q["mode"].as_str() {
                    Some("all") => text.select_all(),
                    Some("clear") => text.clear(),
                    _ => text.select(
                        (coord("x0"), coord("y0")),
                        (coord("x"), coord("y")),
                        q["clicks"].as_u64().unwrap_or(1) as u32,
                    ),
                }
                selection_changed = true;
            }
            "copy" => {
                // UTF-8 in the second frame. Never include document text in logs.
                if let Some(s) = page.field_selection() {
                    payload = s.into_bytes();
                } else if let Some(s) = text.copy(8 << 20) {
                    payload = s.into_bytes();
                } else {
                    reply["tooLarge"] = json!(true);
                }
            }
            "scroll" => {
                restore = None;
                anchor = None;
                page.scroll_by(q["by"].as_i64().unwrap_or(0) as i32);
                paint = true;
            }
            "find" => {
                restore = None;
                anchor = None;
                reply["count"] = json!(page.search(u, q["index"].as_u64().unwrap_or(0) as usize));
                paint = true;
            }
            "click" => {
                restore = None;
                anchor = None;
                text.clear();
                selection_changed = true;
                let x = q["x"].as_f64().unwrap_or(0.) as f32;
                let y = q["y"].as_f64().unwrap_or(0.) as f32;
                payload = answer(page.press(x, y), &mut reply);
                paint = reply["next"].is_null() && reply["submit"].is_null();
                reflow = paint;
            }
            "edit" => {
                restore = None;
                anchor = None;
                let range = q["replace"].as_array().and_then(|r| {
                    Some((r.first()?.as_u64()? as usize, r.get(1)?.as_u64()? as usize))
                });
                let typed = String::from_utf8_lossy(&body);
                let action = q["action"].as_str().unwrap_or("");
                let action = page.edit(action, q["extend"] == true, &typed, range);
                payload = answer(action, &mut reply);
                paint = reply["next"].is_null() && reply["submit"].is_null();
            }
            "choose" => {
                page.choose(q["index"].as_u64().unwrap_or(u64::MAX) as usize);
                paint = true;
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
        if paint {
            reflow |= page.update();
            page.resize(w, h);
            if reflow || viewport != (w, h) {
                let mut next = page.text_map();
                if op != "load" {
                    next.restore_from(&text);
                }
                text = next;
                viewport = (w, h);
                if let Some(y) = restore {
                    page.scroll_by(y - page.scroll);
                } else if let Some(id) = &anchor {
                    page.jump_to(id);
                }
            }
            // Compact cursor and link regions for the visible viewport only.
            // Limit metadata even if a document contains thousands of long URLs.
            let mut budget = 128 << 10;
            let mut hits = Vec::new();
            for ([x, y, width, height], node) in text.visible(page.scroll, h as i32).take(2048) {
                let link = page.link_for(node).filter(|link| link.len() <= budget);
                if let Some(u) = &link {
                    budget -= u.len();
                }
                hits.push(json!([x, y, width, height, link]));
            }
            for (x, y, w, h) in page.field_boxes().into_iter().take(256) {
                hits.push(json!([x, y, w, h, null]));
            }
            reply["hits"] = Value::Array(hits);
            reply["field"] = json!(page
                .field_state()
                .map(|f| json!({"caret": f.caret, "selection": f.selection})));
            reply["title"] = json!(page.doc.title().chars().take(128).collect::<String>());
            reply["back"] = json!(history.relative(-1).is_some());
            reply["forward"] = json!(history.relative(1).is_some());
            reply["scroll"] = json!(page.scroll);
            if op == "draw" && q["icons"] == true {
                let k = scale as i32;
                let icons = page.inline_icons().into_iter();
                reply["icons"] = json!(icons.map(|(u, w, h)| (u, w * k, h * k)).collect::<Vec<_>>());
            }
            page.set_scale(scale);
            reply["scale"] = json!(scale);
            payload = page.paint();
        }
        if paint || selection_changed {
            reply["selected"] = json!(text.has_selection());
            reply["highlights"] = json!(text
                .highlights(page.scroll, h as i32)
                .take(4096)
                .collect::<Vec<_>>());
        }
        send(out, &serde_json::to_vec(&reply)?)?;
        send(out, &payload)?;
        out.flush()?;
    }
}
fn main() -> io::Result<()> {
    webly_software::install_system().map_err(io::Error::other)?;
    // Nothing from a page has been read yet. Without the sandbox there is no renderer.
    #[cfg(target_os = "macos")]
    sandbox::enter().map_err(io::Error::other)?;
    match run(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(()),
        r => r,
    }
}
