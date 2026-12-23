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
    // Script-driven universal headers otherwise show every collapsed dropdown
    // inline. Keep the primary navigation usable without loading the widget.
    if doc
        .descendants(doc.root)
        .any(|n| doc.is_tag(n, "uhf-header"))
    {
        // Prefer the linked brand's own accessible label when its image lives
        // on a third-party host. Preserve the original link and destination.
        let brands: Vec<_> = doc
            .descendants(doc.root)
            .filter(|&n| {
                doc.is_tag(n, "a")
                    && doc.is_tag(doc.parent_element(n), "uhf-brand")
                    && doc.text_content(n).trim().is_empty()
            })
            .collect();
        for n in brands {
            if let Some(label) = doc.attr(n, "aria-label").map(String::from) {
                doc.set_text_content(n, &label);
            }
        }
        // A live price supplied by a remote script would otherwise appear
        // as a dollar sign followed by a permanent loading indicator.
        let prices: Vec<_> = doc
            .descendants(doc.root)
            .filter(|&n| {
                doc.is_tag(doc.parent_element(n), "dynamic-price")
                    && doc.attr(n, "class") == Some("ellipsis-loading")
            })
            .collect();
        for n in prices {
            doc.set_text_content(n, "Live pricing · Coming soon");
        }
        let style = doc.create_element("style");
        doc.set_text_content(style, "
            uhf-header, uhf-contextual-nav { display:block; background:#fff; color:#262626 }
            uhf-header { padding:12px 18px; border-bottom:1px solid #ddd }
            uhf-header uhf-actions, uhf-header uhf-promo-banner { display:none }
            uhf-header a { display:inline-block; padding:5px 8px; color:#175897; font:14px/1.4 Arial; text-decoration:none }
            uhf-header .uhf-skip-link { font-size:12px }
            uhf-header uhf-brand a { color:#30343b; font-size:18px; font-weight:bold }
            uhf-header uhf-brand { display:inline-block }
            store-announcement[countdown=active],
            store-card-promo [slot=card-promo__read-more-label],
            store-card-promo [slot=card-promo__read-less-label] { display:none }
            store-card-promo { display:block; padding:16px 0; line-height:1.5 }
            dynamic-price { display:block; margin:8px 0; color:#53616f; font-size:14px }
            main.microsoft-template-layout-container { display:block; padding:18px 26px }
        ");
        doc.append_child(doc.root, style);
    }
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
    let mut label = "Unsupported feature · Coming soon";
    let (title, explanation) = match kind {
        "crash" => {
            label = "Page stopped";
            (
                "This page isn’t working",
                "Webly’s renderer stopped twice on this page. Your other tabs and this tab’s history are safe. Go back, or reload to try again.",
            )
        }
        "form" => {
            label = "Form already sent";
            (
                "Send the form again?",
                "This page was the answer to a form. Webly does not send a form twice by itself, because that could repeat an order or a message. Go back to the form if you want to send it again.",
            )
        }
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
    </style><main><b>{label}</b><h1>{title}</h1><p>{explanation}</p></main>"#
    );
    Page::new(base, &markup, w, h)
}
