//! Single-tab renderer over length-prefixed stdin/stdout. A host owns I/O and
//! supplies document bytes. Only built-in, immutable pages may execute scripts.
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use webly_browser::{address_of, bundled, web_search_url, History, Page, ABOUT, HOME};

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
fn run(input: &mut impl Read, out: &mut impl Write) -> io::Result<()> {
    let mut history = History::default();
    let mut page = Page::new(HOME, "", 1, 1);
    let mut dirty = false;
    loop {
        let q: Value = serde_json::from_slice(&receive(input, 65536)?)?;
        let op = q["op"].as_str().unwrap_or("");
        let body = receive(input, 8 << 20)?;
        let u = q["url"].as_str().unwrap_or("");
        let w = q["w"].as_u64().unwrap_or(1).clamp(1, 4096) as usize;
        let h = q["h"].as_u64().unwrap_or(1).clamp(1, 4096) as usize;
        let mut reply = json!({});
        let mut paint = false;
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
                reply["next"] = json!(history.relative(q["by"].as_i64().unwrap_or(0) as isize))
            }
            "load" => {
                page = if let Some(html) = bundled(u) {
                    let mut p = Page::new(u, html, w, h);
                    p.run_trusted(|| 0.);
                    p
                } else {
                    Page::new(u, &String::from_utf8_lossy(&body), w, h)
                };
                dirty = false;
                history.commit(u.into(), q["by"].as_i64().map(|n| n as isize));
                reply["resources"] = json!(page
                    .resources()
                    .into_iter()
                    .map(|(url, image)| json!({"url":url,"image":image}))
                    .collect::<Vec<_>>());
                paint = true;
            }
            "css" => {
                page.add_css(u.into(), String::from_utf8_lossy(&body).into_owned());
                dirty = true;
            }
            "image" => {
                page.add_rgba(u.into(), w, h, body);
                dirty = true;
            }
            "draw" => paint = true,
            "scroll" => {
                page.scroll_by(q["by"].as_i64().unwrap_or(0) as i32);
                paint = true;
            }
            "find" => {
                reply["count"] = json!(page.search(u, q["index"].as_u64().unwrap_or(0) as usize));
                paint = true;
            }
            "click" => {
                reply["next"] = json!(page.click(
                    q["x"].as_f64().unwrap_or(0.) as f32,
                    q["y"].as_f64().unwrap_or(0.) as f32
                ));
                paint = reply["next"].is_null();
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
        let pixels = if paint {
            if dirty {
                page.refresh();
                dirty = false
            }
            page.resize(w, h);
            reply["title"] = json!(page.doc.title().chars().take(128).collect::<String>());
            reply["back"] = json!(history.relative(-1).is_some());
            reply["forward"] = json!(history.relative(1).is_some());
            reply["scroll"] = json!(page.scroll);
            page.paint()
        } else {
            Vec::new()
        };
        send(out, &serde_json::to_vec(&reply)?)?;
        send(out, &pixels)?;
        out.flush()?;
    }
}
fn main() -> io::Result<()> {
    webly_software::install_system().map_err(io::Error::other)?;
    match run(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(()),
        r => r,
    }
}
