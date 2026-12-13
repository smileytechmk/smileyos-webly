//! Placeholder for parts of a page the engine cannot show yet: `<video>`, `<audio controls>`,
//! embedded pages (`<iframe>`: video players, maps, other sites) and script-drawn `<canvas>`.
//!
//! Instead of an empty grey box the reader sees what is missing: an icon, "Video is not
//! supported yet" and "Coming soon". Media used as decoration (a silent autoplay background
//! video, a canvas laid behind the page) gets no text: its poster picture or nothing.
//!
//! The texts come from the embedder (`set_labels`, the kernel gives its translated strings);
//! without one they are English.

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::paint::{Item, TextFx};
use super::{LBox, TextMeasure};
use crate::css::style::Position;
use crate::css::values::Color;
use crate::dom::{Document, NONE};

/// What is missing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Missing {
    Video,
    Audio,
    Map,
    /// another site shown inside the page
    Frame,
    /// drawing made by a script
    Canvas,
}

static LABELS: AtomicUsize = AtomicUsize::new(0);

/// `f(kind)` answers (title, second line) in the reader's language, e.g.
/// ("Video is not supported yet", "Coming soon").
pub fn set_labels(f: fn(Missing) -> (String, String)) {
    LABELS.store(f as usize, Ordering::Relaxed);
}

fn labels(kind: Missing) -> (String, String) {
    let p = LABELS.load(Ordering::Relaxed);
    if p != 0 {
        // SAFETY: only `set_labels` stores here, and it stores a `fn(Missing) -> (String, String)`
        let f: fn(Missing) -> (String, String) = unsafe { core::mem::transmute::<usize, fn(Missing) -> (String, String)>(p) };
        return f(kind);
    }
    let title = match kind {
        Missing::Video => "Video is not supported yet",
        Missing::Audio => "Audio is not supported yet",
        Missing::Map => "Maps are not supported yet",
        Missing::Frame => "Embedded pages are not supported yet",
        Missing::Canvas => "Canvas graphics are not supported yet",
    };
    (String::from(title), String::from("Coming soon"))
}

/// What an embedded page is, by its address (video players and maps are named as such).
pub fn frame_kind(src: &str) -> Missing {
    let s = src.to_ascii_lowercase();
    let host_path = s.split("://").nth(1).unwrap_or(&s);
    const VIDEO: [&str; 9] = ["youtube.com/embed", "youtube-nocookie.com/embed", "player.vimeo.com", "dailymotion.com/embed", "facebook.com/plugins/video", "player.twitch.tv", "tiktok.com/embed", "rumble.com/embed", "videopress.com/embed"];
    const AUDIO: [&str; 3] = ["w.soundcloud.com", "open.spotify.com/embed", "embed.music.apple.com"];
    const MAP: [&str; 4] = ["google.com/maps", "maps.google.", "openstreetmap.org/export", "bing.com/maps"];
    if VIDEO.iter().any(|v| host_path.contains(v)) {
        Missing::Video
    } else if AUDIO.iter().any(|v| host_path.contains(v)) {
        Missing::Audio
    } else if MAP.iter().any(|v| host_path.contains(v)) {
        Missing::Map
    } else {
        Missing::Frame
    }
}

/// The 24x24 line icon of a kind as an SVG picture address, drawn in `color`.
fn icon_url(kind: Missing, color: Color) -> String {
    let shape = match kind {
        Missing::Video => r#"<rect x="2.5" y="5" width="19" height="14" rx="3"/><path d="M10 9.2v5.6l5-2.8z"/>"#,
        Missing::Audio => r#"<path d="M4 10v4h3l4 3.5v-11L7 10z"/><path d="M15 9.5a3.5 3.5 0 0 1 0 5"/><path d="M17.5 7a7 7 0 0 1 0 10"/>"#,
        Missing::Map => r#"<path d="M12 21s-6.5-5.6-6.5-10.2a6.5 6.5 0 0 1 13 0C18.5 15.4 12 21 12 21z"/><circle cx="12" cy="10.5" r="2.3"/>"#,
        Missing::Frame => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M2.5 9h19"/><path d="M6 6.6h.1M9 6.6h.1"/>"#,
        Missing::Canvas => r#"<rect x="3" y="3" width="18" height="18" rx="3"/><path d="M7 16l3.5-4.5 2.5 3 2-2.5 2 4"/><circle cx="9" cy="8.5" r="1.3"/>"#,
    };
    alloc::format!(
        r#"data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="%23{:02x}{:02x}{:02x}" stroke-opacity="{:.2}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        color.r, color.g, color.b, color.a as f32 / 255.0, shape
    )
}

fn ri(v: f32) -> i32 {
    crate::css::values::round_i(v)
}

fn text_item(text: &str, x: f32, y: f32, w: f32, px: f32, bold: bool, color: Color) -> Item {
    Item::Text { x: ri(x), y: ri(y), w: ri(w), text: alloc::sync::Arc::from(text), px: ri(px).max(1) as u16, bold, italic: false, mono: false, color, underline: false, strike: false, node: NONE, link: NONE, fx: TextFx::default() }
}

/// Paints the placeholder of frame-like box `b` into its content box.
pub(crate) fn paint(out: &mut Vec<Item>, doc: &Document, measure: &dyn TextMeasure, b: &LBox, x: f32, y: f32, w: f32, h: f32, op: f32) {
    if b.node == NONE || w < 1.0 || h < 1.0 {
        return;
    }
    let tag = doc.tag(b.node);
    let has = |a: &str| doc.attr(b.node, a).is_some();
    let s = &b.style;
    let behind = matches!(s.position, Position::Absolute | Position::Fixed);
    // where an embedded page comes from ("www.youtube.com"): shown small under the words
    let mut from = String::new();
    let (kind, quiet) = match tag {
        // a silent autoplay video is decoration (hero backgrounds), not something to watch
        "video" => (Missing::Video, behind || (has("autoplay") && !has("controls"))),
        "audio" => (Missing::Audio, false),
        "iframe" => {
            let src = doc.attr(b.node, "src").or_else(|| doc.attr(b.node, "data-src")).unwrap_or("");
            let k = frame_kind(src);
            if let Some(rest) = src.split("://").nth(1) {
                let host = rest.split(['/', '?', '#']).next().unwrap_or("");
                if !host.is_empty() && host.len() <= 48 {
                    from.push_str(host);
                }
            }
            // an empty frame, or one a script fills later, says nothing
            (k, src.is_empty() || src.starts_with("about:") || src.starts_with("javascript:"))
        }
        "canvas" => (Missing::Canvas, behind),
        _ => return,
    };
    let radius = ri(crate::css::values::clampf(s.radius[0].resolve(w).unwrap_or(0.0), 0.0, 24.0));
    // the picture a video shows before it plays
    let poster = if tag == "video" { doc.attr(b.node, "poster").filter(|p| !p.is_empty()) } else { None };
    if let Some(p) = poster {
        out.push(Item::Image { x: ri(x), y: ri(y), w: ri(w), h: ri(h), url: String::from(p), radius, cover: true });
    }
    if quiet || w < 40.0 || h < 24.0 {
        return;
    }
    let (title, soon) = labels(kind);
    // on a poster: a dark chip at the bottom; a video without one: a dark player face (the
    // site's own still picture under it shows through, Facebook puts one there); otherwise
    // a soft card in the text colour
    let ink = Color { a: (s.color.a as f32 * op) as u8, ..s.color };
    let with_a = |c: Color, a: f32| Color { a: (c.a as f32 * a) as u8, ..c };
    let (fg, fg_soft) = if poster.is_some() || kind == Missing::Video {
        if poster.is_none() {
            out.push(Item::Rect { x: ri(x), y: ri(y), w: ri(w), h: ri(h), color: Color { r: 0x10, g: 0x12, b: 0x16, a: (190.0 * op) as u8 }, radius });
        }
        (Color { r: 255, g: 255, b: 255, a: (255.0 * op) as u8 }, Color { r: 255, g: 255, b: 255, a: (200.0 * op) as u8 })
    } else {
        out.push(Item::Rect { x: ri(x), y: ri(y), w: ri(w), h: ri(h), color: with_a(ink, 0.07), radius: radius.max(if w >= 120.0 && h >= 60.0 { 10 } else { 4 }) });
        (with_a(ink, 0.78), with_a(ink, 0.55))
    };
    let pad = 12.0;
    // the biggest of three sizes the title fits in
    let mut title_px = if w >= 260.0 { 14.0 } else { 12.0 };
    while title_px > 11.0 && measure.width(&title, title_px, true) > w - 2.0 * pad {
        title_px -= 1.0;
    }
    let soon_px = if title_px > 12.0 { title_px - 2.0 } else { 11.0 };
    let tw = measure.width(&title, title_px, true);
    let sw = if soon.is_empty() { 0.0 } else { measure.width(&soon, soon_px, false) };
    // the title on one line, or split at the space that makes the two halves most alike
    let mut lines: Vec<(String, f32)> = Vec::new();
    if tw <= w - 2.0 * pad {
        lines.push((title.clone(), tw));
    } else if poster.is_none() {
        let mut best: Option<(f32, usize)> = None;
        for (i, _) in title.match_indices(' ') {
            let widest = super::fmax(measure.width(&title[..i], title_px, true), measure.width(&title[i + 1..], title_px, true));
            if best.map(|b| widest < b.0).unwrap_or(true) {
                best = Some((widest, i));
            }
        }
        if let Some((widest, i)) = best.filter(|b| b.0 <= w - 2.0 * pad) {
            let _ = widest;
            lines.push((String::from(&title[..i]), measure.width(&title[..i], title_px, true)));
            lines.push((String::from(&title[i + 1..]), measure.width(&title[i + 1..], title_px, true)));
        }
    }
    let fits_title = !lines.is_empty();
    let line = |px: f32| px * 1.3;
    if poster.is_some() {
        // chip: "Video is not supported yet · Coming soon" bottom left, over the picture
        if !fits_title || h < 44.0 {
            return;
        }
        let both = !soon.is_empty() && tw + 14.0 + sw <= w - 2.0 * pad - 20.0;
        let cw = tw + if both { 14.0 + sw } else { 0.0 } + 20.0;
        let ch = line(title_px) + 10.0;
        let (cx, cy) = (x + pad, y + h - pad - ch);
        out.push(Item::Rect { x: ri(cx), y: ri(cy), w: ri(cw), h: ri(ch), color: Color { r: 0, g: 0, b: 0, a: (165.0 * op) as u8 }, radius: ri(ch / 2.0) });
        out.push(text_item(&title, cx + 10.0, cy + 5.0, tw, title_px, true, fg));
        if both {
            out.push(text_item(&soon, cx + 10.0 + tw + 14.0, cy + 5.0 + (title_px - soon_px) * 0.6, sw, soon_px, false, fg_soft));
        }
        return;
    }
    let icon = if h >= 110.0 && w >= 120.0 { 36.0 } else if h >= 84.0 { 26.0 } else { 0.0 };
    let title_h = line(title_px) * lines.len() as f32;
    // the words first: an icon only where it still fits above them
    let icon = if icon > 0.0 && h < icon + 8.0 + title_h + 12.0 { 0.0 } else { icon };
    let show_soon = !soon.is_empty() && sw <= w - 2.0 * pad && fits_title && h >= title_h + line(soon_px) + 12.0 + if icon > 0.0 { icon + 8.0 } else { 0.0 };
    let mut block = 0.0;
    if icon > 0.0 {
        block += icon + 8.0;
    }
    block += title_h;
    if show_soon {
        block += 3.0 + line(soon_px);
    }
    let from_w = if from.is_empty() { 0.0 } else { measure.width(&from, 11.0, false) };
    let show_from = show_soon && from_w > 0.0 && from_w <= w - 2.0 * pad && h >= block + 8.0 + line(11.0) + 12.0;
    if show_from {
        block += 8.0 + line(11.0);
    }
    if !fits_title && icon == 0.0 {
        // too narrow for the words: a small icon alone, if even that fits
        let side = if w < h { w } else { h } - 8.0;
        let side = if side > 24.0 { 24.0 } else { side };
        if side >= 14.0 {
            out.push(Item::Image { x: ri(x + (w - side) / 2.0), y: ri(y + (h - side) / 2.0), w: ri(side), h: ri(side), url: icon_url(kind, fg), radius: 0, cover: false });
        }
        return;
    }
    let mut cy = y + (h - block) / 2.0;
    if icon > 0.0 {
        out.push(Item::Image { x: ri(x + (w - icon) / 2.0), y: ri(cy), w: ri(icon), h: ri(icon), url: icon_url(kind, fg), radius: 0, cover: false });
        cy += icon + 8.0;
    }
    for (t, lw) in &lines {
        out.push(text_item(t, x + (w - lw) / 2.0, cy + title_px * 0.15, *lw, title_px, true, fg));
        cy += line(title_px);
    }
    if show_soon {
        out.push(text_item(&soon, x + (w - sw) / 2.0, cy + 3.0 + soon_px * 0.15, sw, soon_px, false, fg_soft));
        cy += 3.0 + line(soon_px);
    }
    if show_from {
        out.push(text_item(&from, x + (w - from_w) / 2.0, cy + 8.0, from_w, 11.0, false, with_a(ink, 0.42)));
    }
}
