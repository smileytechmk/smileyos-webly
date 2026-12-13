//! Static-document fallbacks for hosts which do not execute downloaded scripts.
use crate::Page;
use alloc::{format, string::String, vec::Vec};
use smiley_web::{
    dom::{Document, NONE},
    html,
};

/// Preserve alternative content next to the engine's unsupported-media cards.
/// Do not run scripts, request iframe pages or expose invisible tracking elements.
pub(crate) fn prepare(doc: &mut Document) {
    prepare_cards(doc, None);
}

/// A host with live frame support supplies its localized labels and retains
/// control over frame loading and script alternatives.
pub fn prepare_native(doc: &mut Document, embedded: &str, soon: &str) {
    prepare_cards(doc, Some(&format!("{embedded} · {soon}")));
}

fn prepare_cards(doc: &mut Document, native_label: Option<&str>) {
    let Some(body) = doc.descendants(doc.root).find(|&n| doc.is_tag(n, "body")) else {
        return;
    };
    let candidates: Vec<_> = doc
        .descendants(body)
        .filter(|&n| {
            matches!(
                doc.tag(n),
                "video" | "audio" | "canvas" | "object" | "embed" | "noscript" | "iframe"
            )
        })
        .collect();
    for n in candidates {
        if doc.attr(n, "hidden").is_some() || doc.attr(n, "aria-hidden") == Some("true") {
            continue;
        }
        let parent = doc.node(n).parent;
        if parent == NONE {
            continue;
        }
        match doc.tag(n) {
            "noscript" | "iframe" if native_label.is_some() => continue,
            "noscript" => {
                // The parser keeps noscript markup as raw text. Recover human-readable
                // alternatives, avoiding image-only beacons and duplicate style sheets.
                let raw = doc.text_content(n);
                if raw.len() > 64 * 1024 {
                    continue;
                }
                let raw = raw.trim();
                if raw.is_empty() || raw.starts_with('<') && !raw.contains("<a ") {
                    continue;
                }
                doc.element_mut(n).unwrap().name = String::from("div");
                doc.remove_children(n);
                html::parse_fragment(doc, n, raw);
                if doc
                    .text_content(n)
                    .to_ascii_lowercase()
                    .contains("javascript")
                {
                    let label = doc.create_element("div");
                    doc.set_attr(label,"style","position:relative;z-index:1;padding:10px;color:#17626c;background:#eef5f6;font-size:15px;font-weight:bold");
                    doc.set_text_content(
                        label,
                        "Remote JavaScript is not supported yet · Coming soon",
                    );
                    doc.insert_before(n, label, doc.node(n).first_child);
                }
            }
            "object" | "embed" => {
                let el = doc.element_mut(n).unwrap();
                el.name = String::from("div");
                let card = doc.create_element("div");
                doc.set_attr(
                    card,
                    "style",
                    "background:#eef3f6;color:#263849;padding:16px;border-radius:10px",
                );
                doc.set_text_content(
                    card,
                    native_label.unwrap_or("Embedded content is not supported yet · Coming soon"),
                );
                doc.insert_before(n, card, doc.node(n).first_child);
            }
            "iframe" => {
                if doc.attr(n, "srcdoc").is_some() && doc.attr(n, "src").is_none() {
                    // Mark an inline document as nonempty for the existing frame card.
                    doc.set_attr(n, "src", "#inline");
                }
            }
            _ => {
                if doc.is_tag(n, "audio") && doc.attr(n, "controls").is_none() {
                    continue;
                }
                let before = doc.node(n).next;
                let links: Vec<_> = doc
                    .descendants(n)
                    .filter(|&id| doc.is_tag(id, "a") && doc.attr(id, "href").is_some())
                    .collect();
                for link in links {
                    doc.insert_before(parent, link, before);
                }
            }
        }
    }
}

pub fn unsupported(base: &str, kind: &str, w: usize, h: usize) -> Page {
    // Only local strings go into this page, never response bytes, URLs or MIME parameters.
    let (title, explanation) = match kind {
        "pdf" => ("PDF documents", "Webly can’t display this PDF yet."),
        "audio" => ("Audio playback", "Webly can’t play this audio file yet."),
        "video" => ("Video playback", "Webly can’t play this video file yet."),
        "script" => (
            "Interactive page",
            "This page needs remote JavaScript to show its content. Remote scripts are disabled in this preview.",
        ),
        _ => ("File format", "Webly can’t display this type of file yet."),
    };
    let markup = format!(
        r#"<!doctype html><title>{title} — Webly</title><style>
    body{{background:#f5f7fa;color:#253747;font:16px/1.5 Arial;margin:10vh auto;padding:0 24px;max-width:510px}}
    main{{background:white;padding:28px;border-radius:16px;border:1px solid #dae3ec}}
    b{{color:#11757a}} h1{{font-size:26px;margin:12px 0}} p{{margin:8px 0;color:#425769}}
    </style><main><b>Unsupported feature · Coming soon</b><h1>{title}</h1><p>{explanation}</p></main>"#
    );
    Page::new(base, &markup, w, h)
}
