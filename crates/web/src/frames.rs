//! Embedded pages (`<iframe>`): each frame's document is a child document in the same node
//! arena (a detached `NodeData::Document` node, registered in `Document::frames`), cascaded
//! here so `layout::build` can splice the frame's box subtree under the iframe's box. The
//! main cascade, layout and `getElementById` never walk into it.
//!
//! The host (Webly, the host examples) owns the network:
//! - `attach_inline` registers what needs no network (`srcdoc`, no `src` / `about:blank`),
//! - `take_loads` says which frames to fetch (a new `src`, or a navigation a script, a link or
//!   a form asked for, maybe a POST), and the host hands each body back with `set_src_content`
//!   (`load_failed` when it could not be fetched),
//! - `wanted_sheets` says which stylesheets the frame documents link to / `@import` (the host
//!   hands each back with `FrameSheets::insert`, `cascade_frames_with` applies them, and the
//!   host fires each link's `load` / `error` from `take_sheet_events`).
//!
//! Page scripts reach a frame through `iframe.contentDocument` / `contentWindow` (same-origin
//! frames: a real document; others: a window with `postMessage` / `location` only). A frame
//! document with `<script>`s runs them in a realm of its own (`script::realms`, F2: its own
//! VM, `Frame::realm`); a `<script>` a script adds to another document is not run. A frame
//! document whose load finished has `load_pending` set: the script side fires `load` at the
//! frame's window and at the iframe on its next tick (after the frame's own scripts ran:
//! `Frame::realm_busy`).

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::css::selectors::State;
use crate::css::style::{Cascade, Styles};
use crate::css::{self, MediaEnv, Origin, RuleIndex, Stylesheet};
use crate::dom::{Document, Frame, FrameNav, NodeId, NONE};
use crate::layout::unsupported::{frame_kind, Missing};

/// Default size of an `<iframe>` with no width / height (CSS replaced-element defaults).
const DEFAULT_W: f32 = 300.0;
const DEFAULT_H: f32 = 150.0;
/// Frames inside frames: at most this deep (a page that embeds itself must not nest forever).
pub const MAX_DEPTH: usize = 4;
/// At most this many frame documents in a page.
pub const MAX_FRAMES: usize = 24;

/// A short key identifying inline `srcdoc` content, so an unchanged `srcdoc` is not reparsed
/// on every restyle (FNV-1a of the content).
fn srcdoc_key(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("srcdoc:{:016x}", h)
}

fn starts_with_ci(s: &str, p: &str) -> bool {
    s.len() >= p.len() && s.as_bytes()[..p.len()].eq_ignore_ascii_case(p.as_bytes())
}

/// True for an `src` the engine can load as an embedded document. Excludes empty,
/// `about:`, `javascript:` and `data:` (an empty document is shown for those).
fn loadable_src(src: &str) -> bool {
    let s = src.trim();
    !s.is_empty() && !starts_with_ci(s, "about:") && !starts_with_ci(s, "javascript:") && !starts_with_ci(s, "data:") && !s.starts_with('#')
}

/// The document a frame shows comes from no address (`about:blank`, `javascript:`, empty).
fn blank_url(u: &str) -> bool {
    let s = u.trim();
    s.is_empty() || starts_with_ci(s, "about:blank") || starts_with_ci(s, "javascript:")
}

/// Every `<iframe>` in the main document and in the frame documents (frames nest), with the
/// Document node it is in. Breadth first: an outer frame comes before the frames inside it.
pub fn iframes(doc: &Document) -> Vec<(NodeId, NodeId)> {
    let mut out = Vec::new();
    let mut roots = alloc::vec![doc.root];
    let mut i = 0;
    while i < roots.len() && i <= MAX_FRAMES {
        let r = roots[i];
        i += 1;
        for n in doc.descendants(r) {
            if doc.is_tag(n, "iframe") {
                out.push((n, r));
                if let Some(f) = doc.frames.get(&n) {
                    if !roots.contains(&f.root) {
                        roots.push(f.root);
                    }
                }
            }
        }
    }
    out
}

/// How many frame levels hold `n` (0 = the main document).
pub fn depth_of(doc: &Document, n: NodeId) -> usize {
    let mut d = 0;
    let mut t = doc.top_of(n);
    while t != NONE && t != doc.root && d <= MAX_DEPTH + 1 {
        let owner = doc.frame_owner(t);
        if owner == NONE {
            break;
        }
        d += 1;
        t = doc.top_of(owner);
    }
    d
}

/// The `<iframe>` whose document holds `node`; NONE for the main document (or a detached node).
pub fn frame_of(doc: &Document, node: NodeId) -> NodeId {
    if doc.frames.is_empty() {
        return NONE;
    }
    doc.frame_owner(doc.top_of(node))
}

/// The URL of the document rooted at `root` (`document.URL`): `page_url` for the main one.
pub fn doc_url(doc: &Document, root: NodeId, page_url: &str) -> String {
    let owner = doc.frame_owner(root);
    match doc.frames.get(&owner) {
        Some(f) => f.url.clone(),
        None => String::from(page_url),
    }
}

/// The URL whose origin the document rooted at `root` has: `about:blank` / `about:srcdoc`
/// frames take the origin of the document they are in.
fn origin_url(doc: &Document, root: NodeId, page_url: &str) -> String {
    let mut r = root;
    for _ in 0..=MAX_DEPTH + 1 {
        let owner = doc.frame_owner(r);
        let Some(f) = doc.frames.get(&owner) else { return String::from(page_url) };
        if !starts_with_ci(&f.url, "about:") {
            return f.url.clone();
        }
        r = doc.top_of(owner);
    }
    String::from(page_url)
}

/// `<base href>` of the document rooted at `root` (first one in its head).
fn base_href(doc: &Document, root: NodeId) -> Option<&str> {
    let head = doc.head_of(root);
    if head == NONE {
        return None;
    }
    doc.element_children(head).find(|&c| doc.is_tag(c, "base") && doc.attr(c, "href").is_some()).and_then(|c| doc.attr(c, "href"))
}

/// The base URL of the document rooted at `root`: its `<base href>` or its own URL;
/// `about:blank` / `about:srcdoc` frames use the base of the document they are in.
pub fn base_of_doc(doc: &Document, root: NodeId, page_base: &str) -> String {
    if root == doc.root || root == NONE || doc.frames.is_empty() {
        return String::from(page_base);
    }
    let owner = doc.frame_owner(root);
    let Some(f) = doc.frames.get(&owner) else { return String::from(page_base) };
    let own = if starts_with_ci(&f.url, "about:") {
        // inherits: the base of the iframe's own document (bounded: frames nest MAX_DEPTH deep)
        if depth_of(doc, owner) > MAX_DEPTH + 1 {
            String::from(page_base)
        } else {
            base_of_doc(doc, doc.top_of(owner), page_base)
        }
    } else {
        f.url.clone()
    };
    match base_href(doc, root) {
        Some(h) => crate::url::resolve(&own, h.trim()),
        None => own,
    }
}

/// The base URL for resolving an address in `node`'s document (`page_base` in the main
/// document): links, forms, `src` / `href` properties, `baseURI`.
pub fn base_of(doc: &Document, node: NodeId, page_base: &str) -> String {
    if doc.frames.is_empty() {
        return String::from(page_base);
    }
    base_of_doc(doc, doc.top_of(node), page_base)
}

/// True if a script of the page (`page_url`) may reach into the frame's document: the same
/// origin (a frame without an address has the origin of the document it is in), and not a
/// `sandbox` frame without `allow-same-origin`.
pub fn accessible(doc: &Document, iframe: NodeId, page_url: &str, page_base: &str) -> bool {
    if let Some(sb) = doc.attr(iframe, "sandbox") {
        if !sb.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("allow-same-origin")) {
            return false;
        }
    }
    let url = match doc.frames.get(&iframe) {
        Some(f) if !starts_with_ci(&f.url, "about:") => f.url.clone(),
        Some(_) => return true,
        None => match doc.attr(iframe, "src") {
            // not registered yet: what its src will load
            Some(s) if loadable_src(s) && doc.attr(iframe, "srcdoc").is_none() => crate::url::resolve(&base_of(doc, iframe, page_base), s.trim()),
            _ => return true,
        },
    };
    let mine = origin_url(doc, doc.top_of(iframe), page_url);
    crate::url::origin(&url).eq_ignore_ascii_case(&crate::url::origin(&mine)) && crate::url::origin(page_url).eq_ignore_ascii_case(&crate::url::origin(&mine))
}

/// An `<iframe>` named `name` (`<a target=name>`, `<form target=name>`): in the main
/// document or in a frame's.
pub fn find_by_name(doc: &Document, name: &str) -> NodeId {
    if name.is_empty() {
        return NONE;
    }
    iframes(doc).into_iter().map(|(i, _)| i).find(|&i| doc.attr(i, "name") == Some(name)).unwrap_or(NONE)
}

/// Where a link / form goes (HTML "choosing a navigable").
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    /// the page itself (the top document)
    Top,
    /// this `<iframe>`'s frame
    Frame(NodeId),
    /// a new tab (`_blank`)
    NewTab,
}

/// Where `el` (an `<a>` / `<area>` / `<form>`) navigates: the submitter's `formtarget`, else
/// its `target`, else the document's `<base target>`. `_self` / none = the frame it is in
/// (the page for the main document); a name that no frame has = the page.
pub fn target_of(doc: &Document, el: NodeId, submitter: NodeId) -> Target {
    let root = doc.top_of(el);
    let t = (if submitter != NONE { doc.attr(submitter, "formtarget") } else { None })
        .or_else(|| doc.attr(el, "target"))
        .or_else(|| {
            let head = doc.head_of(root);
            if head == NONE {
                None
            } else {
                doc.element_children(head).find(|&c| doc.is_tag(c, "base") && doc.attr(c, "target").is_some()).and_then(|c| doc.attr(c, "target"))
            }
        })
        .unwrap_or("")
        .trim();
    let here = frame_of(doc, el);
    let lower = t.to_ascii_lowercase();
    match lower.as_str() {
        "" | "_self" => {
            if here == NONE {
                Target::Top
            } else {
                Target::Frame(here)
            }
        }
        "_top" => Target::Top,
        "_parent" => {
            let up = if here == NONE { NONE } else { frame_of(doc, here) };
            if up == NONE {
                Target::Top
            } else {
                Target::Frame(up)
            }
        }
        "_blank" => Target::NewTab,
        _ => match find_by_name(doc, t) {
            NONE => Target::Top,
            f => Target::Frame(f),
        },
    }
}

/// Drops frames whose `<iframe>` left the page (or whose document was replaced): their
/// documents go with them. Returns how many.
fn prune(doc: &mut Document) -> usize {
    if doc.frames.is_empty() {
        return 0;
    }
    let gone: Vec<NodeId> = doc.frames.keys().copied().filter(|&i| !doc.is_tag(i, "iframe") || !doc.is_connected(i)).collect();
    for i in &gone {
        doc.frames.remove(i);
    }
    gone.len()
}

/// The frame of `iframe`, made now with an empty document (`about:blank`) if it has none yet:
/// what an iframe holds before (or instead of) a loaded page. `fire_load`: its `load` event
/// fires (an iframe with no `src`; not one whose page is still to come). NONE when the frame
/// cannot have a document (not in the page, too deep, too many frames).
pub fn ensure_blank(doc: &mut Document, iframe: NodeId, fire_load: bool) -> NodeId {
    if let Some(f) = doc.frames.get(&iframe) {
        return f.root;
    }
    if !doc.is_tag(iframe, "iframe") || !doc.is_connected(iframe) || doc.frames.len() >= MAX_FRAMES || depth_of(doc, iframe) >= MAX_DEPTH {
        return NONE;
    }
    let root = crate::html::parse_child_document(doc, "");
    let mut f = Frame::new(root, "about:blank", "about:blank");
    f.load_pending = fire_load;
    doc.frames.insert(iframe, f);
    root
}

/// The frame shows a fresh empty document at `url` (`about:blank`, or the address that could
/// not be loaded); its `load` fires.
fn reset_blank(doc: &mut Document, iframe: NodeId, url: &str) {
    let root = crate::html::parse_child_document(doc, "");
    let old = doc.frames.remove(&iframe);
    let mut f = Frame::new(root, url, url);
    if let Some(o) = old {
        f.src_seen = o.src_seen;
        f.referrer = o.referrer;
    }
    doc.frames.insert(iframe, f);
    prune(doc);
}

/// Registers the frames whose content needs no network: `srcdoc` (parsed into a child
/// document) and frames with no `src` / `about:blank` (an empty document, as browsers show).
/// Drops frames whose iframe left the page. Idempotent: an unchanged `srcdoc` is not parsed
/// again. Run before the cascade. Returns how many frames changed.
pub fn attach_inline(doc: &mut Document, page_url: &str) -> usize {
    let mut changed = prune(doc);
    for (iframe, owner_root) in iframes(doc) {
        if attach_inner(doc, iframe, owner_root, page_url, false) {
            changed += 1;
        }
    }
    changed
}

/// `attach_inline` for one iframe a script just added or changed (`src` / `srcdoc`): its
/// document is there at once (scripts read `contentWindow` / `contentDocument` right after
/// appending an iframe). An iframe whose page is still to load gets an empty document to
/// hold its place (not video players / maps: they keep their card). True when it changed.
pub fn attach_one(doc: &mut Document, iframe: NodeId, page_url: &str) -> bool {
    if !doc.is_tag(iframe, "iframe") || !doc.is_connected(iframe) {
        return false;
    }
    let owner_root = doc.top_of(iframe);
    attach_inner(doc, iframe, owner_root, page_url, true)
}

fn attach_inner(doc: &mut Document, iframe: NodeId, owner_root: NodeId, page_url: &str, placeholder: bool) -> bool {
    if let Some(sd) = doc.attr(iframe, "srcdoc").map(String::from) {
        let key = srcdoc_key(&sd);
        if doc.frames.get(&iframe).map(|f| f.key == key).unwrap_or(false) {
            return false;
        }
        if (!doc.frames.contains_key(&iframe) && doc.frames.len() >= MAX_FRAMES) || depth_of(doc, iframe) >= MAX_DEPTH {
            return false;
        }
        let root = crate::html::parse_child_document(doc, &sd);
        let mut f = Frame::new(root, &key, "about:srcdoc");
        f.referrer = doc_url(doc, owner_root, page_url);
        doc.frames.insert(iframe, f);
        prune(doc);
        return true;
    }
    let src = doc.attr(iframe, "src").unwrap_or("");
    if !blank_url(src) && !starts_with_ci(src.trim(), "data:") {
        // an address: `take_loads` loads it
        if placeholder && !doc.frames.contains_key(&iframe) && loadable_src(src) {
            let url = crate::url::resolve(&base_of_doc(doc, owner_root, page_url), src.trim());
            if frame_kind(&url) == Missing::Frame {
                return ensure_blank(doc, iframe, false) != NONE;
            }
        }
        return false;
    }
    let wanted = if src.trim().is_empty() { "" } else { "about:blank" };
    match doc.frames.get(&iframe) {
        None => {
            if ensure_blank(doc, iframe, true) == NONE {
                return false;
            }
            if let Some(f) = doc.frames.get_mut(&iframe) {
                f.src_seen = String::from(wanted);
            }
            true
        }
        // a script set `src = "about:blank"` on a frame that shows a page, or took its
        // srcdoc away: empty it
        Some(f) if (!wanted.is_empty() && f.src_seen != wanted && !f.src_seen.is_empty()) || f.key.starts_with("srcdoc:") => {
            reset_blank(doc, iframe, "about:blank");
            if let Some(f) = doc.frames.get_mut(&iframe) {
                f.src_seen = String::from(wanted);
            }
            true
        }
        Some(_) => false,
    }
}

/// A frame load the host should start: GET `url` (POST `post` when a form was sent into the
/// frame) as an iframe document, with `referrer` as the page that asked.
#[derive(Clone, Debug)]
pub struct FrameLoad {
    pub iframe: NodeId,
    pub url: String,
    pub post: Option<Vec<u8>>,
    pub referrer: String,
}

/// True if `url` is the address of `iframe`'s own document or of one around it (a page that
/// embeds itself would nest forever).
fn is_ancestor_url(doc: &Document, iframe: NodeId, page_url: &str, url: &str) -> bool {
    let u = crate::url::without_fragment(url);
    if crate::url::without_fragment(page_url) == u {
        return true;
    }
    let mut t = doc.top_of(iframe);
    for _ in 0..=MAX_DEPTH + 1 {
        let owner = doc.frame_owner(t);
        let Some(f) = doc.frames.get(&owner) else { return false };
        if crate::url::without_fragment(&f.url) == u {
            return true;
        }
        t = doc.top_of(owner);
    }
    false
}

/// What to fetch now: navigations scripts / links / forms asked for, then frames whose `src`
/// is new or changed (an iframe the page just got, or a script set `src`). Each is handed
/// out once; the host loads it and calls `set_src_content` / `load_failed`. Video players and
/// maps are left out (they keep their "not supported" card), so are pages inside themselves.
pub fn take_loads(doc: &mut Document, page_url: &str, page_base: &str) -> Vec<FrameLoad> {
    let mut out = Vec::new();
    // navigations (`contentWindow.location = ..`, a form / link aimed at the frame)
    let navs: Vec<(NodeId, FrameNav)> = doc.frames.iter_mut().filter_map(|(&i, f)| f.nav.take().map(|n| (i, n))).collect();
    for (iframe, nav) in navs {
        if !doc.is_connected(iframe) {
            continue;
        }
        if blank_url(&nav.url) {
            reset_blank(doc, iframe, "about:blank");
            continue;
        }
        if !loadable_src(&nav.url) || is_ancestor_url(doc, iframe, page_url, &nav.url) {
            continue;
        }
        if let Some(f) = doc.frames.get_mut(&iframe) {
            f.referrer = nav.referrer.clone();
        }
        out.push(FrameLoad { iframe, url: nav.url, post: nav.post, referrer: nav.referrer });
    }
    // new / changed `src`
    for (iframe, owner_root) in iframes(doc) {
        if doc.attr(iframe, "srcdoc").is_some() {
            continue;
        }
        let Some(src) = doc.attr(iframe, "src") else { continue };
        if !loadable_src(src) {
            continue;
        }
        let url = crate::url::resolve(&base_of_doc(doc, owner_root, page_base), src.trim());
        if doc.frames.get(&iframe).map(|f| f.src_seen == url).unwrap_or(false) {
            continue;
        }
        if frame_kind(&url) != Missing::Frame || is_ancestor_url(doc, iframe, page_url, &url) {
            continue;
        }
        if ensure_blank(doc, iframe, false) == NONE {
            continue;
        }
        let referrer = doc_url(doc, owner_root, page_url);
        if let Some(f) = doc.frames.get_mut(&iframe) {
            f.src_seen = url.clone();
            f.nav = None;
            f.referrer = referrer.clone();
        }
        out.push(FrameLoad { iframe, url, post: None, referrer });
    }
    out
}

/// Asks for a navigation of `iframe`'s frame (the host loads it: `take_loads`). A change of
/// the `#fragment` only moves the address. `javascript:` addresses are not run. False when
/// the frame cannot navigate (not in the page).
pub fn navigate(doc: &mut Document, iframe: NodeId, url: &str, post: Option<Vec<u8>>, referrer: &str) -> bool {
    let u = url.trim();
    if starts_with_ci(u, "javascript:") {
        return false;
    }
    if ensure_blank(doc, iframe, false) == NONE {
        return false;
    }
    let Some(f) = doc.frames.get_mut(&iframe) else { return false };
    if post.is_none() && u.contains('#') && crate::url::without_fragment(u) == crate::url::without_fragment(&f.url) {
        f.url = String::from(u);
        return true;
    }
    f.nav = Some(FrameNav { url: String::from(u), post, referrer: String::from(referrer) });
    true
}

/// A fetched frame page arrived: parse it into a new child document and register it (the
/// old document and the frames in it go). `url` is the address it came from (after
/// redirects): the frame document's URL and base. Its `load` fires at the next script tick.
pub fn set_src_content(doc: &mut Document, iframe: NodeId, url: &str, html: &str) -> NodeId {
    let root = crate::html::parse_child_document(doc, html);
    let old = doc.frames.remove(&iframe);
    let mut f = Frame::new(root, url, url);
    if let Some(o) = old {
        f.src_seen = o.src_seen;
        f.nav = o.nav;
        f.referrer = o.referrer;
    }
    doc.frames.insert(iframe, f);
    prune(doc);
    root
}

/// A frame page could not be loaded (network error, refused): the frame shows an empty
/// document at that address, and its `load` still fires (browsers show an error page).
pub fn load_failed(doc: &mut Document, iframe: NodeId, url: &str) {
    if doc.is_connected(iframe) {
        reset_blank(doc, iframe, url);
    }
}

/// The HTML a frame shows for a response: an HTML page as it is, a picture or plain text in
/// a page of their own, anything else (a download, a PDF) as an empty page.
pub fn frame_html(content_type: &str, url: &str, body: &[u8]) -> String {
    let ct = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if ct.is_empty() || ct == "text/html" || ct == "application/xhtml+xml" {
        return crate::encoding::decode(body, content_type).into();
    }
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    if ct.starts_with("image/") {
        return format!("<!DOCTYPE html><html><body style=\"margin:0\"><img src=\"{}\" style=\"max-width:100%\"></body></html>", esc(url));
    }
    if ct.starts_with("text/") || ct == "application/json" || ct == "application/javascript" {
        let text = crate::encoding::decode(body, content_type);
        return format!("<!DOCTYPE html><html><body><pre style=\"white-space:pre-wrap\">{}</pre></body></html>", esc(&text));
    }
    String::new()
}

/// Cascades every registered frame's child document into `styles`, each with its own sheets
/// (UA + the frame's inline `<style>`) and a frame-size media env. `styles` must come from
/// the main cascade (so `initial` is set and every node has a slot). Without the frames'
/// `<link>` sheets: `cascade_frames_with` has them.
pub fn cascade_frames(doc: &Document, styles: &mut Styles, page: &MediaEnv) {
    cascade_frames_at(doc, styles, page, "")
}

/// `cascade_frames` with the page's base URL (`url()` in a frame's `style` attributes).
pub fn cascade_frames_at(doc: &Document, styles: &mut Styles, page: &MediaEnv, page_base: &str) {
    cascade_frames_with(doc, styles, page, page_base, &mut FrameSheets::default())
}

/// `cascade_frames_at` with the frames' `<link>` / `@import` sheets the host loaded
/// (`sheets`): a frame's sheets apply in document order, as a page's (UA, then each `<link>`
/// with its `@import`s first, and each `<style>`, if its `media` matches the frame's size).
pub fn cascade_frames_with(doc: &Document, styles: &mut Styles, page: &MediaEnv, page_base: &str, sheets: &mut FrameSheets) {
    for (&iframe, frame) in &doc.frames {
        let root_el = doc.doc_element_of(frame.root);
        if root_el == NONE || styles.nodes.len() < doc.nodes.len() {
            continue;
        }
        let env = frame_env(doc, iframe, page);
        let base = base_of_doc(doc, frame.root, page_base);
        let idx = frame_index(doc, frame.root, &env, &base, sheets);
        Cascade { index: &idx, env, state: State::none(), base: &base }.compute_subtree(doc, root_el, styles);
    }
}

/// The media env for a frame: its content size (from the iframe's width / height attributes,
/// or the replaced-element defaults), with the page's dark-mode setting.
fn frame_env(doc: &Document, iframe: NodeId, page: &MediaEnv) -> MediaEnv {
    let (w, h) = frame_size_attr(doc, iframe);
    MediaEnv { width: w.unwrap_or(DEFAULT_W), height: h.unwrap_or(DEFAULT_H), dark: page.dark }
}

// ------------------------------------------------------------ frame stylesheets

/// At most this many stylesheets (links + imports) are loaded for the frames of one page.
pub const MAX_FRAME_SHEETS: usize = 48;
/// `@import`s inside frame sheets are followed this deep.
const IMPORT_DEPTH: usize = 3;
/// Rule indexes kept for frame documents (`FrameSheets::indexes`).
const KEPT_INDEXES: usize = 8;

/// The stylesheets of the frame documents of a page: what their `<link rel=stylesheet>`s and
/// `@import`s load (the host fetches them: `wanted_sheets`, then `insert`), the links whose
/// `load` / `error` event fired (`take_sheet_events`), and the rule indexes built for frames,
/// kept between restyles (the page restyles often, a frame's sheets rarely change).
#[derive(Default)]
pub struct FrameSheets {
    /// address -> the parsed sheet; None = it failed or was refused (the frame goes on
    /// without it)
    loaded: BTreeMap<String, Option<Arc<Stylesheet>>>,
    /// link -> the address its event fired for (a new `href` loads and fires again)
    fired: BTreeMap<NodeId, String>,
    /// `take_sheet_events` has something to look at: a sheet arrived, a link waited for its
    /// frame's scripts, or the document changed since (`events_gen`)
    events_due: bool,
    events_gen: u32,
    /// (what it was built from: `frame_index`, the index, the sheets in it - kept alive so
    /// their addresses in the key stay theirs), most recently used last
    indexes: Vec<(u64, Arc<RuleIndex>, Vec<Arc<Stylesheet>>)>,
    /// the UA sheet, parsed once
    ua: Option<Arc<Stylesheet>>,
}

impl FrameSheets {
    /// The sheet at `url` (an address `wanted_sheets` gave) arrived; None = it failed or was
    /// refused.
    pub fn insert(&mut self, url: &str, sheet: Option<Arc<Stylesheet>>) {
        self.loaded.insert(String::from(url), sheet);
        self.events_due = true;
    }

    /// How many sheets are done (loaded or failed).
    pub fn len(&self) -> usize {
        self.loaded.len()
    }

    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty()
    }

    /// How many of them failed.
    pub fn failed(&self) -> usize {
        self.loaded.values().filter(|s| s.is_none()).count()
    }

    fn get(&self, url: &str) -> Option<&Arc<Stylesheet>> {
        self.loaded.get(url).and_then(|s| s.as_ref())
    }
}

/// A stylesheet of a frame document: a `<link>` (and the address it loads) or a `<style>`.
enum SheetSrc {
    Link(NodeId, String),
    Style(NodeId),
}

/// The address a `<link>` loads a stylesheet from (resolved against `base`); None for other
/// links, alternate / disabled sheets and an empty `href`.
fn stylesheet_href(e: &crate::dom::Element, base: &str) -> Option<String> {
    let rel = e.attr("rel")?.to_ascii_lowercase();
    let mut kinds = rel.split_ascii_whitespace();
    if !kinds.clone().any(|r| r == "stylesheet") || kinds.any(|r| r == "alternate") || e.has_attr("disabled") {
        return None;
    }
    let h = e.attr("href")?.trim();
    if h.is_empty() {
        return None;
    }
    Some(crate::url::resolve(base, h))
}

/// The `<link>` / `<style>` sheets of the document rooted at `root`, in document order.
fn sheet_sources(doc: &Document, root: NodeId, base: &str) -> Vec<SheetSrc> {
    let mut out = Vec::new();
    for n in doc.descendants(root) {
        let Some(e) = doc.element(n) else { continue };
        match e.name.as_str() {
            "link" => {
                if let Some(u) = stylesheet_href(e, base) {
                    out.push(SheetSrc::Link(n, u));
                }
            }
            "style" => out.push(SheetSrc::Style(n)),
            _ => {}
        }
    }
    out
}

fn has_import(text: &str) -> bool {
    text.as_bytes().windows(7).any(|w| w.eq_ignore_ascii_case(b"@import"))
}

/// The stylesheets the frame documents use that `sheets` does not have yet: their
/// `<link rel=stylesheet>`s (also one whose `media` does not match now: a page switches it on
/// from its `load` event), then the `@import`s of their loaded sheets and `<style>`s - as
/// (address, address of the frame document: the request's referrer). The host loads each and
/// hands it back with `FrameSheets::insert`; at most `MAX_FRAME_SHEETS` for a page.
pub fn wanted_sheets(doc: &Document, page_base: &str, sheets: &FrameSheets) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for f in doc.frames.values() {
        if doc.doc_element_of(f.root) == NONE {
            continue;
        }
        let base = base_of_doc(doc, f.root, page_base);
        for src in sheet_sources(doc, f.root, &base) {
            match src {
                SheetSrc::Link(_, u) => want_sheet(sheets, &u, &f.url, 0, &mut out),
                SheetSrc::Style(n) => {
                    let text = doc.text_content(n);
                    if has_import(&text) {
                        let sh = css::parse_stylesheet_at(&text, &base);
                        want_imports(sheets, &sh, &f.url, 1, &mut out);
                    }
                }
            }
        }
    }
    out
}

fn want_sheet(sheets: &FrameSheets, url: &str, from: &str, depth: usize, out: &mut Vec<(String, String)>) {
    if out.iter().any(|w| w.0 == url) {
        return;
    }
    match sheets.loaded.get(url) {
        None => {
            if sheets.loaded.len() + out.len() < MAX_FRAME_SHEETS {
                out.push((String::from(url), String::from(from)));
            }
        }
        Some(Some(sh)) if depth < IMPORT_DEPTH => want_imports(sheets, sh, from, depth + 1, out),
        Some(_) => {}
    }
}

fn want_imports(sheets: &FrameSheets, sh: &Stylesheet, from: &str, depth: usize, out: &mut Vec<(String, String)>) {
    for r in &sh.rules {
        if let css::Rule::Import(u, _) = r {
            want_sheet(sheets, u, from, depth, out);
        }
    }
}

/// What a frame's rule index is built from, in order.
enum Part {
    Sheet(Arc<Stylesheet>),
    /// a `<style>`'s text
    Inline(String),
}

/// A loaded sheet with the `@import`s it has (loaded ones whose media matches), imports first.
fn push_with_imports(sheets: &FrameSheets, sh: &Arc<Stylesheet>, env: &MediaEnv, depth: usize, parts: &mut Vec<Part>) {
    if depth < IMPORT_DEPTH {
        push_imports(sheets, sh, env, depth, parts);
    }
    parts.push(Part::Sheet(sh.clone()));
}

fn push_imports(sheets: &FrameSheets, sh: &Stylesheet, env: &MediaEnv, depth: usize, parts: &mut Vec<Part>) {
    for r in &sh.rules {
        if let css::Rule::Import(u, media) = r {
            if css::media_matches(media, env) {
                if let Some(i) = sheets.get(u) {
                    push_with_imports(sheets, i, env, depth + 1, parts);
                }
            }
        }
    }
}

/// The rule index of a frame document (UA CSS, then its sheets as `cascade_frames_with` says),
/// kept in `sheets` by what it was built from.
fn frame_index(doc: &Document, root: NodeId, env: &MediaEnv, base: &str, sheets: &mut FrameSheets) -> Arc<RuleIndex> {
    let mut parts: Vec<Part> = Vec::new();
    for src in sheet_sources(doc, root, base) {
        let n = match &src {
            SheetSrc::Link(n, _) | SheetSrc::Style(n) => *n,
        };
        if !doc.attr(n, "media").map(|m| css::media_attr_matches(m, env)).unwrap_or(true) {
            continue;
        }
        match src {
            SheetSrc::Link(_, u) => {
                if let Some(sh) = sheets.get(&u).cloned() {
                    push_with_imports(sheets, &sh, env, 0, &mut parts);
                }
            }
            SheetSrc::Style(n) => {
                let text = doc.text_content(n);
                if has_import(&text) {
                    push_imports(sheets, &css::parse_stylesheet_at(&text, base), env, 0, &mut parts);
                }
                parts.push(Part::Inline(text));
            }
        }
    }
    let key = {
        use core::hash::Hasher;
        let mut h = css::Fnv::default();
        h.write_u32(env.width.to_bits());
        h.write_u32(env.height.to_bits());
        h.write_u8(env.dark as u8);
        h.write(base.as_bytes());
        for p in &parts {
            match p {
                Part::Sheet(sh) => {
                    h.write_u8(1);
                    h.write_usize(Arc::as_ptr(sh) as usize);
                }
                Part::Inline(t) => {
                    h.write_u8(2);
                    h.write_usize(t.len());
                    h.write(t.as_bytes());
                }
            }
        }
        h.finish()
    };
    if let Some(i) = sheets.indexes.iter().position(|x| x.0 == key) {
        let e = sheets.indexes.remove(i);
        let idx = e.1.clone();
        sheets.indexes.push(e);
        return idx;
    }
    let ua = sheets.ua.get_or_insert_with(|| Arc::new(css::parse_stylesheet(css::ua::UA_CSS))).clone();
    let mut idx = RuleIndex::default();
    idx.add_sheet(&ua, Origin::Ua, env);
    let mut kept = Vec::new();
    for p in parts {
        match p {
            Part::Sheet(sh) => {
                idx.add_sheet(&sh, Origin::Author, env);
                kept.push(sh);
            }
            Part::Inline(t) => idx.add_sheet(&css::parse_stylesheet_at(&t, base), Origin::Author, env),
        }
    }
    let idx = Arc::new(idx);
    if sheets.indexes.len() >= KEPT_INDEXES {
        sheets.indexes.remove(0);
    }
    sheets.indexes.push((key, idx.clone(), kept));
    idx
}

/// The stylesheet `<link>`s of frame documents whose sheet is done (loaded or failed) and whose
/// `load` / `error` event is due: (link, failed), each once per address. The host fires them
/// (`Script::fire_simple`, in the realm of the link's document). A frame that runs scripts of
/// its own gets them once its realm ran the document's scripts (`Frame::realm_busy`, as a
/// page's links after its scripts), so the handlers they attach see them.
pub fn take_sheet_events(doc: &Document, page_base: &str, sheets: &mut FrameSheets) -> Vec<(NodeId, bool)> {
    let mut out = Vec::new();
    if doc.frames.is_empty() || (!sheets.events_due && doc.generation == sheets.events_gen) {
        return out;
    }
    sheets.events_due = false;
    sheets.events_gen = doc.generation;
    for (&iframe, f) in &doc.frames {
        if doc.doc_element_of(f.root) == NONE {
            continue;
        }
        let base = base_of_doc(doc, f.root, page_base);
        let mut due: Vec<(NodeId, String)> = Vec::new();
        for src in sheet_sources(doc, f.root, &base) {
            if let SheetSrc::Link(n, u) = src {
                if sheets.loaded.contains_key(&u) && sheets.fired.get(&n) != Some(&u) {
                    due.push((n, u));
                }
            }
        }
        if due.is_empty() {
            continue;
        }
        // a frame whose scripts did not run yet: its realm is not there yet, or still busy
        if (f.realm == 0 || f.realm_busy) && !scripts_blocked(doc, iframe) && has_scripts(doc, f.root) {
            sheets.events_due = true;
            continue;
        }
        for (n, u) in due {
            out.push((n, sheets.get(&u).is_none()));
            sheets.fired.insert(n, u);
        }
    }
    out
}

/// The content size a frame's box should use when nothing else sizes it: the iframe's
/// width / height attributes, or the replaced-element defaults (300x150). Used by layout.
pub fn frame_size_attr(doc: &Document, iframe: NodeId) -> (Option<f32>, Option<f32>) {
    let num = |a: &str| {
        doc.attr(iframe, a)
            .and_then(|v| v.trim().trim_end_matches("px").trim().parse::<f32>().ok())
            .filter(|v| *v > 0.0)
    };
    (num("width"), num("height"))
}

/// Frames whose `load` event is due (cleared): outer frames first. The script side fires them.
/// A frame whose own scripts still run (`realm_busy`) waits.
pub fn take_load_events(doc: &mut Document) -> Vec<NodeId> {
    take_load_events_in(doc, None)
}

/// `take_load_events` for the iframes in the documents of script realm `realm` only (0 = the
/// page and the frame documents inside it that run no scripts of their own); None = all.
pub fn take_load_events_in(doc: &mut Document, realm: Option<u32>) -> Vec<NodeId> {
    // (called every script tick: the page is walked only when a load is due)
    if !doc.frames.values().any(|f| f.load_pending && f.writing.is_none() && !f.realm_busy) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (iframe, owner_root) in iframes(doc) {
        if let Some(r) = realm {
            if realm_of_doc(doc, owner_root) != r {
                continue;
            }
        }
        if let Some(f) = doc.frames.get_mut(&iframe) {
            if f.load_pending && f.writing.is_none() && !f.realm_busy {
                f.load_pending = false;
                out.push(iframe);
            }
        }
    }
    out
}

/// The script realm whose code handles the document rooted at `root`: the realm of the nearest
/// frame document around it (itself included) that runs its own scripts, 0 for the page (also
/// for frame documents without scripts of their own: the page's scripts reach into them).
pub fn realm_of_doc(doc: &Document, root: NodeId) -> u32 {
    if doc.frames.is_empty() {
        return 0;
    }
    let mut r = root;
    for _ in 0..=MAX_DEPTH + 2 {
        if r == doc.root || r == NONE {
            return 0;
        }
        let owner = doc.frame_owner(r);
        let Some(f) = doc.frames.get(&owner) else { return 0 };
        if f.realm != 0 && f.root == r {
            return f.realm;
        }
        r = doc.top_of(owner);
    }
    0
}

/// `realm_of_doc` for the document `node` is in (0 for a node in no document).
pub fn realm_of_node(doc: &Document, node: NodeId) -> u32 {
    if doc.frames.is_empty() || node == NONE || node as usize >= doc.nodes.len() {
        return 0;
    }
    realm_of_doc(doc, doc.top_of(node))
}

/// How deep `n` is in the page, counting through the frames around it: a frame document's
/// nodes are deeper than the iframe that shows them (a hit test takes the deepest box under
/// a point; counted inside its own document only, a frame's content lost to the iframe).
pub fn depth_in_page(doc: &Document, n: NodeId) -> usize {
    let (mut d, mut c, mut hops) = (0usize, n, 0usize);
    while c != NONE && (c as usize) < doc.nodes.len() && d < 100_000 {
        let p = doc.node(c).parent;
        if p != NONE {
            c = p;
            d += 1;
            continue;
        }
        // the top of a frame document: on from its iframe
        if doc.frames.is_empty() || hops > MAX_DEPTH + 1 {
            break;
        }
        let owner = doc.frame_owner(c);
        if owner == NONE {
            break;
        }
        hops += 1;
        c = owner;
        d += 1;
    }
    d
}

/// The node of the document rooted at `root` that `n` is in or under: `n` itself, or the
/// iframe of that document whose frame (or a frame inside it) holds `n`; NONE when `n` is
/// not under that document (in a document around it, detached). `elementFromPoint` of a
/// document never answers with a node of a frame inside it, only with the iframe.
pub fn in_doc(doc: &Document, n: NodeId, root: NodeId) -> NodeId {
    let mut c = n;
    for _ in 0..=MAX_DEPTH + 2 {
        if c == NONE {
            return NONE;
        }
        let t = doc.top_of(c);
        if t == root {
            return c;
        }
        if t == NONE || t == doc.root || doc.frames.is_empty() {
            return NONE;
        }
        c = doc.frame_owner(t);
    }
    NONE
}

/// The parent of `n` through frames: for the top of a frame document, its iframe.
pub fn parent_in_page(doc: &Document, n: NodeId) -> NodeId {
    if n == NONE || n as usize >= doc.nodes.len() {
        return NONE;
    }
    let p = doc.node(n).parent;
    if p != NONE || doc.frames.is_empty() {
        return p;
    }
    doc.frame_owner(n)
}

/// What the pointer over `n` (a hit test's answer) points at: over an iframe whose document
/// is shown, that document's root element (the pointer events of a frame go to its document,
/// also where none of its content has a box); else `n`.
pub fn pointer_target(doc: &Document, n: NodeId) -> NodeId {
    if n == NONE || doc.frames.is_empty() || !doc.is_tag(n, "iframe") {
        return n;
    }
    match doc.frames.get(&n) {
        Some(f) => {
            let el = doc.doc_element_of(f.root);
            if el != NONE {
                el
            } else {
                n
            }
        }
        None => n,
    }
}

/// The origin (`scheme://host[:port]`) of the document rooted at `root` (`about:` frames have
/// the origin of the document they are in); `page_url` is the main document's address.
pub fn doc_origin(doc: &Document, root: NodeId, page_url: &str) -> String {
    let u = if root == doc.root || root == NONE { String::from(page_url) } else { origin_url(doc, root, page_url) };
    crate::url::origin(&u)
}

/// True if the document rooted at `root` has `<script>`s that would run (classic or module).
pub fn has_scripts(doc: &Document, root: NodeId) -> bool {
    doc.descendants(root).any(|n| {
        if !doc.is_tag(n, "script") {
            return false;
        }
        let ty = doc.attr(n, "type").map(|t| t.trim().to_ascii_lowercase());
        match ty.as_deref() {
            None | Some("") | Some("module") => true,
            Some(t) => t.contains("javascript") || t.contains("ecmascript"),
        }
    })
}

/// True if a `sandbox` attribute on the iframe keeps its document's scripts from running.
pub fn scripts_blocked(doc: &Document, iframe: NodeId) -> bool {
    match doc.attr(iframe, "sandbox") {
        Some(sb) => !sb.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("allow-scripts")),
        None => false,
    }
}

/// A short line about a frame for the FRAME log: where it is from, how deep, how big.
pub fn describe(doc: &Document, iframe: NodeId) -> String {
    let Some(f) = doc.frames.get(&iframe) else { return String::from("(no frame)") };
    let nodes = doc.descendants(f.root).count();
    format!("{} | depth {} | {} nodes | name '{}'", crate::netdiag::log_url(&f.url), depth_of(doc, iframe), nodes, doc.attr(iframe, "name").unwrap_or(""))
}

/// The `<script>`s of a frame's document (they run in a realm of their own: `script::Script`
/// makes one at its next tick), for the FRAME log: how many, the servers of the external ones,
/// the size of the inline code. None = no scripts.
pub fn scripts_note(doc: &Document, iframe: NodeId) -> Option<String> {
    let f = doc.frames.get(&iframe)?;
    let (mut n, mut inline_bytes) = (0usize, 0usize);
    let mut hosts: Vec<String> = Vec::new();
    let base = base_of_doc(doc, f.root, "");
    for d in doc.descendants(f.root) {
        if !doc.is_tag(d, "script") {
            continue;
        }
        n += 1;
        match doc.attr(d, "src").map(str::trim).filter(|s| !s.is_empty()) {
            Some(src) => {
                let h = String::from(crate::url::host(&crate::url::resolve(&base, src)));
                if !hosts.contains(&h) && hosts.len() < 6 {
                    hosts.push(h);
                }
            }
            None => inline_bytes += doc.text_content(d).len(),
        }
    }
    if n == 0 {
        return None;
    }
    let blocked = if scripts_blocked(doc, iframe) { ", sandboxed: not run" } else { "" };
    Some(format!("{} scripts (external from: {}; {} KB inline){}", n, if hosts.is_empty() { String::from("-") } else { hosts.join(", ") }, inline_bytes.div_ceil(1024), blocked))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_lifecycle() {
        let mut doc = crate::html::parse("<html><body><iframe id=a></iframe><iframe id=b src='x.html' name=bee></iframe><iframe id=c srcdoc='<p>hi'></iframe></body></html>");
        let page = "https://example.com/dir/page.html";
        let a = doc.get_element_by_id("a");
        let b = doc.get_element_by_id("b");
        let c = doc.get_element_by_id("c");
        assert_eq!(attach_inline(&mut doc, page), 2);
        assert!(doc.frames.contains_key(&a) && doc.frames.contains_key(&c) && !doc.frames.contains_key(&b));
        assert_eq!(doc.frames[&c].url, "about:srcdoc");
        assert_eq!(base_of(&doc, doc.frames[&c].root, page), page);
        let loads = take_loads(&mut doc, page, page);
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].url, "https://example.com/dir/x.html");
        assert!(take_loads(&mut doc, page, page).is_empty());
        let root = set_src_content(&mut doc, b, "https://example.com/dir/x.html", "<form action=go></form><a href=y.html>y</a>");
        assert!(doc.is_connected(doc.doc_element_of(root)));
        let form = doc.descendants(root).find(|&n| doc.is_tag(n, "form")).unwrap();
        assert_eq!(base_of(&doc, form, page), "https://example.com/dir/x.html");
        assert_eq!(target_of(&doc, form, NONE), Target::Frame(b));
        assert_eq!(find_by_name(&doc, "bee"), b);
        assert_eq!(take_load_events(&mut doc).len(), 3);
        assert!(accessible(&doc, b, page, page));
        // a navigation into the frame (POST)
        assert!(navigate(&mut doc, b, "https://example.com/post", Some(b"a=1".to_vec()), page));
        let loads = take_loads(&mut doc, page, page);
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].post.as_deref(), Some(&b"a=1"[..]));
        // the iframe leaves the page: its frame goes
        doc.detach(b);
        attach_inline(&mut doc, page);
        assert!(!doc.frames.contains_key(&b));
    }

    #[test]
    fn frame_link_sheets() {
        use crate::css::values::Color;
        let mut doc = crate::html::parse("<iframe id=f src='https://b.org/d/f.html' width=200 height=100></iframe>");
        let page = "https://a.org/";
        let f = doc.get_element_by_id("f");
        assert_eq!(take_loads(&mut doc, page, page).len(), 1);
        let html = "<link rel=stylesheet href=s.css><link rel=stylesheet href=p.css media=print><link rel='alternate stylesheet' href=alt.css><style>@import 'i.css'; #b { color: rgb(0, 0, 9) }</style><p id=a>a</p><p id=b>b</p>";
        let root = set_src_content(&mut doc, f, "https://b.org/d/f.html", html);
        let mut sh = FrameSheets::default();
        let urls = |sh: &FrameSheets, doc: &Document| wanted_sheets(doc, page, sh).into_iter().map(|w| w.0).collect::<Vec<_>>();
        // links (also media=print: a page may switch it on), then a <style>'s @import; not alternate
        assert_eq!(urls(&sh, &doc), ["https://b.org/d/s.css", "https://b.org/d/p.css", "https://b.org/d/i.css"]);
        assert_eq!(wanted_sheets(&doc, page, &sh)[0].1, "https://b.org/d/f.html");
        sh.insert("https://b.org/d/s.css", Some(Arc::new(css::parse_stylesheet_at("@import 'deep.css'; #a { color: rgb(1, 2, 3) }", "https://b.org/d/s.css"))));
        sh.insert("https://b.org/d/p.css", None);
        sh.insert("https://b.org/d/i.css", Some(Arc::new(css::parse_stylesheet("#b { color: rgb(7, 7, 7); font-style: italic }"))));
        // the import of a loaded sheet next
        assert_eq!(urls(&sh, &doc), ["https://b.org/d/deep.css"]);
        sh.insert("https://b.org/d/deep.css", Some(Arc::new(css::parse_stylesheet("#a { color: rgb(9, 9, 9); font-style: italic }"))));
        assert!(urls(&sh, &doc).is_empty());
        // applied in order: an import before its sheet, the <style> after its import
        let env = MediaEnv { width: 800.0, height: 600.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&css::parse_stylesheet(css::ua::UA_CSS), Origin::Ua, &env);
        let mut styles = Cascade { index: &idx, env, state: State::none(), base: page }.compute(&doc);
        cascade_frames_with(&doc, &mut styles, &env, page, &mut sh);
        let by = |id: &str| doc.descendants(root).find(|&n| doc.attr(n, "id") == Some(id)).unwrap();
        let (a, b) = (styles.get(by("a")).unwrap(), styles.get(by("b")).unwrap());
        assert_eq!((a.color, a.italic), (Color::rgb(1, 2, 3), true));
        assert_eq!((b.color, b.italic), (Color::rgb(0, 0, 9), true));
        // the rule index is kept: a second cascade takes it
        cascade_frames_with(&doc, &mut styles, &env, page, &mut sh);
        assert_eq!(sh.indexes.len(), 1);
        // a frame without scripts: every link's event at once (p.css failed), each once
        let mut ev = take_sheet_events(&doc, page, &mut sh);
        ev.sort();
        assert_eq!(ev, [(by_href(&doc, root, "s.css"), false), (by_href(&doc, root, "p.css"), true)]);
        assert!(take_sheet_events(&doc, page, &mut sh).is_empty());
        // a frame whose scripts did not run yet waits for its realm
        let mut doc2 = crate::html::parse("<iframe id=f src='https://b.org/g.html'></iframe>");
        let f2 = doc2.get_element_by_id("f");
        take_loads(&mut doc2, page, page);
        let r2 = set_src_content(&mut doc2, f2, "https://b.org/g.html", "<link rel=stylesheet href=s.css><script>1</script>");
        let mut sh2 = FrameSheets::default();
        sh2.insert("https://b.org/s.css", None);
        assert!(take_sheet_events(&doc2, page, &mut sh2).is_empty());
        doc2.frames.get_mut(&f2).unwrap().realm = 3;
        assert_eq!(take_sheet_events(&doc2, page, &mut sh2), [(by_href(&doc2, r2, "s.css"), true)]);
    }

    fn by_href(doc: &Document, root: NodeId, h: &str) -> NodeId {
        doc.descendants(root).find(|&n| doc.attr(n, "href") == Some(h)).unwrap()
    }

    #[test]
    fn no_self_nesting_and_cross_origin() {
        let mut doc = crate::html::parse("<iframe id=s src='/'></iframe><iframe id=o src='https://other.org/'></iframe>");
        let page = "https://example.com/";
        let s = doc.get_element_by_id("s");
        let o = doc.get_element_by_id("o");
        let loads = take_loads(&mut doc, page, page);
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].iframe, o);
        assert!(!doc.frames.contains_key(&s));
        set_src_content(&mut doc, o, "https://other.org/", "<p>x");
        assert!(!accessible(&doc, o, page, page));
    }
}
