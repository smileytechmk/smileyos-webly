use alloc::{format, string::String, vec::Vec};
use smiley_web::{
    css::style::Styles,
    dom::{Document, NodeId, NONE},
    forms::form_of,
    layout::LayoutResult,
    url as wurl,
};
pub fn hit(
    doc: &Document,
    lr: &LayoutResult,
    styles: Option<&Styles>,
    vx: f32,
    vy: f32,
    scroll_y: f32,
) -> NodeId {
    // `pointer-events: none` and `visibility: hidden` boxes (a full-screen fixed toast,
    // Apple's closed nav flyouts over the top of the page) are not hit: the click / hover
    // goes to what is under them. Hovering the invisible flyouts opened them, and the
    // nav curtain (a full-screen 40% dim) flashed over the page.
    let hittable = |n: NodeId| -> bool {
        styles
            .and_then(|s| s.nodes.get(n as usize))
            .and_then(|s| s.as_ref())
            .map(|s| s.pointer_events && s.visible)
            .unwrap_or(true)
    };
    let mut best = NONE;
    // over a frame whose own content has no box there: the frame's document (its root
    // element) gets the pointer, not the iframe element of the page
    let into_frame = |n: NodeId| smiley_web::frames::pointer_target(doc, n);
    // `rect_shown_at`: not where an `overflow` box cuts the element away (a card scrolled
    // out of its list must not take the click)
    for (i, &(n, x, y, w, h)) in lr.list.fixed_rects.iter().enumerate() {
        if vx >= x
            && vx < x + w
            && vy >= y
            && vy < y + h
            && hittable(n)
            && lr.fixed_rect_shown_at(i, vx, vy)
        {
            best = n;
        }
    }
    if best != NONE {
        return into_frame(best);
    }
    // deepest hittable element under the point (document coordinates); a frame's content
    // is deeper than its iframe (counted through the frames: `depth_in_page`)
    let (dx, dy) = (vx, vy + scroll_y);
    let mut best_depth = 0usize;
    let mut best_i = usize::MAX;
    for (i, &(n, rx, ry, rw, rh)) in lr.rects.iter().enumerate() {
        if dx >= rx
            && dx < rx + rw
            && dy >= ry
            && dy < ry + rh
            && hittable(n)
            && lr.rect_shown_at(i, dx, dy)
        {
            let d = smiley_web::frames::depth_in_page(doc, n);
            if d >= best_depth {
                best = n;
                best_depth = d;
                best_i = i;
            }
        }
    }
    // pinned fixed content (`Item::PinStart`, viewport coordinates): the last rect under
    // the point is the one painted on top. It wins over the page's own box only when it
    // was painted after that box (`pinned_over`): a captcha's challenge bubble lies over
    // the page's text, while a page frozen under a dialog is painted before the dialog
    // (Facebook's "See more" wall: the dialog keeps its clicks).
    let mut pinned = NONE;
    let mut pinned_i = usize::MAX;
    for (i, &(n, x, y, w, h)) in lr.list.pinned_rects.iter().enumerate() {
        if vx >= x
            && vx < x + w
            && vy >= y
            && vy < y + h
            && hittable(n)
            && lr.pinned_rect_shown_at(i, vx, vy)
        {
            pinned = n;
            pinned_i = i;
        }
    }
    if pinned != NONE && (best == NONE || lr.pinned_over(pinned_i, best_i)) {
        return into_frame(pinned);
    }
    into_frame(best)
}

pub fn link(doc: &Document, n: NodeId, base: &str) -> Option<(NodeId, String)> {
    let mut c = n;
    let mut k = 0;
    while c != NONE && k < 64 {
        if doc.is_tag(c, "a") || doc.is_tag(c, "area") {
            if let Some(h) = doc.attr(c, "href") {
                return Some((
                    c,
                    crate::reading::destination(wurl::resolve(
                        &smiley_web::frames::base_of(doc, c, base),
                        h,
                    ))?,
                ));
            }
        }
        c = doc.node(c).parent;
        k += 1;
    }
    None
}

pub fn toggle_target(doc: &Document, n: NodeId) -> Vec<NodeId> {
    let is_toggle = |d: NodeId| {
        doc.is_tag(d, "input")
            && doc.attr(d, "disabled").is_none()
            && matches!(
                doc.attr(d, "type")
                    .map(|t| t.to_ascii_lowercase())
                    .as_deref(),
                Some("checkbox") | Some("radio")
            )
    };
    let mut c = n;
    let mut k = 0;
    while c != NONE && k < 64 {
        if is_toggle(c) {
            let mut out = alloc::vec![c];
            if doc
                .attr(c, "type")
                .map(|t| t.eq_ignore_ascii_case("radio"))
                .unwrap_or(false)
            {
                out.extend(radio_peers(doc, c).into_iter().filter(|&d| d != c));
            }
            return out;
        }
        if doc.is_tag(c, "a") || doc.is_tag(c, "button") {
            return Vec::new();
        }
        if doc.is_tag(c, "label") {
            let f = doc
                .attr(c, "for")
                .map(|f| doc.get_element_by_id(f))
                .unwrap_or(NONE);
            let inner = if f != NONE {
                f
            } else {
                doc.descendants(c)
                    .find(|&d| doc.is_tag(d, "input"))
                    .unwrap_or(NONE)
            };
            if inner != NONE && is_toggle(inner) {
                // radios: remember the group so a cancelled click restores it
                let mut out = alloc::vec![inner];
                if doc
                    .attr(inner, "type")
                    .map(|t| t.eq_ignore_ascii_case("radio"))
                    .unwrap_or(false)
                {
                    out.extend(radio_peers(doc, inner).into_iter().filter(|&d| d != inner));
                }
                return out;
            }
            return Vec::new();
        }
        c = doc.node(c).parent;
        k += 1;
    }
    Vec::new()
}

pub fn radio_peers(doc: &Document, target: NodeId) -> Vec<NodeId> {
    let name = String::from(doc.attr(target, "name").unwrap_or(""));
    let form = form_of(doc, target);
    let scope = if form != NONE && form != target {
        form
    } else {
        doc.root
    };
    doc.descendants(scope)
        .filter(|&d| {
            doc.is_tag(d, "input")
                && doc
                    .attr(d, "type")
                    .map(|t| t.eq_ignore_ascii_case("radio"))
                    .unwrap_or(false)
                && doc.attr(d, "name") == Some(name.as_str())
        })
        .collect()
}

pub fn apply_toggle(doc: &mut Document, t: NodeId) {
    let is_radio = doc
        .attr(t, "type")
        .map(|x| x.eq_ignore_ascii_case("radio"))
        .unwrap_or(false);
    if is_radio {
        for d in radio_peers(doc, t) {
            if let Some(e) = doc.element_mut(d) {
                e.checked = Some(d == t);
            }
        }
    } else if let Some(e) = doc.element_mut(t) {
        let now = e.checked.unwrap_or_else(|| e.has_attr("checked"));
        e.checked = Some(!now);
    }
    doc.form_generation += 1;
}

pub fn is_tracker(url: &str) -> bool {
    const HOSTS: &[&str] = &[
        "googletagmanager.com",
        "google-analytics.com",
        "analytics.google.com",
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "adservice.google.com",
        "connect.facebook.net",
        "facebook.com/tr",
        "hotjar.com",
        "segment.com",
        "segment.io",
        "mixpanel.com",
        "amplitude.com",
        "clarity.ms",
        "newrelic.com",
        "nr-data.net",
        "scorecardresearch.com",
        "quantserve.com",
        "criteo.com",
        "taboola.com",
        "outbrain.com",
        "adsrvr.org",
        "amazon-adsystem.com",
        "bat.bing.com",
        "snap.licdn.com",
        "ads-twitter.com",
        "static.ads-twitter.com",
        "tiktok.com/i18n/pixel",
        "analytics.tiktok.com",
        "cdn.heapanalytics.com",
        "fullstory.com",
        "sentry-cdn.com",
        "browser.sentry-cdn.com",
        "plausible.io",
        "cloudflareinsights.com",
        "2mdn.net",
        "adform.net",
        "adnxs.com",
        "adroll.com",
        "agkn.com",
        "analytics.yahoo.com",
        "bidswitch.net",
        "bizographics.com",
        "bluekai.com",
        "bounceexchange.com",
        "branch.io",
        "casalemedia.com",
        "chartbeat.com",
        "chartbeat.net",
        "crazyegg.com",
        "crwdcntrl.net",
        "demdex.net",
        "doubleverify.com",
        "everesttech.net",
        "exelator.com",
        "eyeota.net",
        "googletagservices.com",
        "hs-analytics.net",
        "imrworldwide.com",
        "krxd.net",
        "list-manage.com/track",
        "liadm.com",
        "mathtag.com",
        "matomo.cloud",
        "mc.yandex.ru",
        "ml314.com",
        "moatads.com",
        "mouseflow.com",
        "omtrdc.net",
        "openx.net",
        "parsely.com",
        "permutive.com",
        "pixel.quantcount.com",
        "pixel.wp.com",
        "pubmatic.com",
        "px.ads.linkedin.com",
        "rlcdn.com",
        "rubiconproject.com",
        "sharethrough.com",
        "simpli.fi",
        "smartadserver.com",
        "statcounter.com",
        "stats.wp.com",
        "t.co/i/adsct",
        "tapad.com",
        "top-fwz1.mail.ru",
        "tremorhub.com",
        "yieldmo.com",
        "zedo.com",
    ];
    let h = wurl::host(url).trim_end_matches('.').to_ascii_lowercase();
    let low = url.to_ascii_lowercase();
    HOSTS.iter().any(|t| {
        if t.contains('/') {
            low.contains(t)
        } else {
            h == *t || h.ends_with(&format!(".{}", t))
        }
    })
}

/// A name or address on this computer or its local network. Unusual number forms count as local:
/// no public site needs them.
pub fn is_local_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let last = h.rsplit('.').next().unwrap_or("");
    if h.starts_with('[') || !h.contains('.') {
        return true;
    }
    if last.starts_with(|c: char| c.is_ascii_digit()) {
        let parts: Vec<Option<u8>> = h.split('.').map(|p| p.parse().ok()).collect();
        return match parts[..] {
            [Some(a), Some(b), Some(_), Some(_)] => match (a, b) {
                (0 | 10 | 127, _) | (169, 254) | (192, 168) => true,
                (100, b) => (64..128).contains(&b),
                (172, b) => (16..32).contains(&b),
                (a, _) => a >= 224,
            },
            _ => true,
        };
    }
    matches!(last, "localhost" | "local" | "internal" | "lan" | "home" | "arpa")
}

/// May a page load this style sheet or picture? A page from the internet must not reach into the
/// local network, and known trackers are never contacted.
pub fn may_load(page: &str, url: &str) -> bool {
    wurl::split(url).scheme.eq_ignore_ascii_case("https")
        && !is_tracker(url)
        && (!is_local_host(wurl::host(url)) || is_local_host(wurl::host(page)))
}

#[test]
fn resource_policy() {
    let page = "https://news.example.org/story";
    for url in [
        "https://news.example.org/a.css",
        "https://cdn.jsdelivr.net/npm/x.css",
        "https://8.8.8.8/x.png",
        "https://172.32.0.1/x.png",
    ] {
        assert!(may_load(page, url), "{url}");
    }
    for url in [
        "http://cdn.example.org/a.css",
        "data:image/png;base64,AA",
        "https://www.google-analytics.com/collect",
        "https://GOOGLE-ANALYTICS.com./collect",
        "https://x@stats.wp.com:443/g.gif",
        "https://localhost/x.png",
        "https://printer/x.png",
        "https://nas.local/x.png",
        "https://127.0.0.1:8443/x.png",
        "https://127.1/x.png",
        "https://2130706433/x.png",
        "https://0x7f.0.0.1/x.png",
        "https://10.1.2.3/x.png",
        "https://192.168.1.1/x.png",
        "https://172.16.0.9/x.png",
        "https://[::1]/x.png",
    ] {
        assert!(!may_load(page, url), "{url}");
    }
    assert!(may_load("https://localhost:8443/", "https://127.0.0.1:8443/x.png"));
}
