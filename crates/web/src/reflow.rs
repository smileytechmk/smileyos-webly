//! Styles of a page after script changes, from earlier styles and the DOM change logs
//! (`Document::attr_log` / `struct_log`): the forced reflow of a script's size read (Webly's
//! `forced_reflow`, harshot) and a host restyle that starts from a kept reflow share it
//! (web-speed-3 L1).

use alloc::vec::Vec;

use crate::css::style::{partial_refusal, AttrDirty, Cascade, Styles};
use crate::dom::{AttrChange, Document, NodeId, NONE};

/// What a restyle starts from.
pub enum Prev<'a> {
    /// no styles yet: everything is cascaded
    None,
    /// styles made when the change logs were empty (the host's own last restyle): every
    /// logged change counts
    Page(&'a Styles),
    /// styles made when the logs held `.1` = (attr, tree) entries (a kept forced reflow): only
    /// the changes logged after them count; they are updated in place
    Kept(Styles, (usize, usize)),
}

/// How a restyle went.
pub struct Restyled {
    pub styles: Styles,
    /// only the elements the changes can affect were cascaded again
    pub partial: bool,
    /// ... in place, visiting only their subtrees (L1.3)
    pub in_place: bool,
    /// why everything was cascaded ("" when partial)
    pub why: &'static str,
    /// (attribute, tree) changes looked at
    pub changes: (usize, usize),
    /// elements marked to be cascaded again
    pub dirty: usize,
}

/// Kill-switch of the marks (web-speed-3 L1.2): false = a forced reflow looks at every change
/// logged since the host's restyle again, even when it starts from the last reflow's styles.
pub static MARKS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// The dirty check takes at most this many changes: beyond, a whole cascade reusing the
/// styles is cheaper (Webly 10-18: 1000 changes 17 ms, 3500 changes 69 ms; a whole cascade
/// reusing styles 13-40 ms).
pub const MAX_CHANGES: usize = 600;

/// Styles of `doc` as it is now, from `prev` (see `Prev`). `in_place`: L1.3 (false =
/// `compute_partial`'s walk over every element, the way before). The frame documents are
/// not done here (`frames::cascade_frames_with` after it). `doc` is only changed for the
/// dirty check, which undoes and redoes attribute changes.
pub fn restyle(cas: &Cascade, doc: &mut Document, prev: Prev<'_>, in_place: bool) -> Restyled {
    let (kept, page, mark) = match prev {
        Prev::None => (None, None, (0, 0)),
        Prev::Page(p) => (None, Some(p), (0, 0)),
        Prev::Kept(s, m) => (Some(s), None, m),
    };
    let whole = |doc: &Document, base: Option<&Styles>, why: &'static str, changes: (usize, usize)| Restyled {
        styles: cas.compute_reusing(doc, base),
        partial: false,
        in_place: false,
        why,
        changes,
        dirty: 0,
    };
    let base: &Styles = match (kept.as_ref(), page) {
        (Some(k), _) => k,
        (None, Some(p)) => p,
        (None, None) => return whole(doc, None, "no styles yet", (0, 0)),
    };
    if doc.log_full {
        return whole(doc, Some(base), "change log overflowed", (0, 0));
    }
    if doc.attr_log.len() < mark.0 || doc.struct_log.len() < mark.1 {
        return whole(doc, Some(base), "change logs emptied since", (0, 0));
    }
    if base.nodes.len() > doc.nodes.len() {
        return whole(doc, Some(base), "fewer nodes", (0, 0));
    }
    // changes inside a frame's document are left out: the frames are cascaded again whole
    // after this, the page's rules say nothing about them
    let (log, slog): (Vec<AttrChange>, Vec<(NodeId, NodeId)>) = {
        let d = &*doc;
        let inside = |n: NodeId| n == NONE || (n as usize) >= d.nodes.len() || d.top_of(n) == d.root || !d.is_document(d.top_of(n));
        (d.attr_log[mark.0..].iter().filter(|a| inside(a.node)).cloned().collect(), d.struct_log[mark.1..].iter().filter(|&&(par, n)| inside(par) && inside(n)).cloned().collect())
    };
    let changes = (log.len(), slog.len());
    if log.len() + slog.len() > MAX_CHANGES {
        return whole(doc, Some(base), "too many changes", changes);
    }
    let ad = if log.is_empty() {
        Some(AttrDirty { dirty: alloc::vec![false; doc.nodes.len()], flips: 0, rules: 0, elements: 0, first: None, top: alloc::string::String::new() })
    } else {
        cas.attr_dirty(doc, &log)
    };
    let Some(mut d) = ad else {
        return whole(doc, Some(base), partial_refusal(), changes);
    };
    // a rule writes an attribute's value into generated content: the changed elements get
    // their styles again even when no selector flipped
    if cas.index.content_attr {
        for a in &log {
            if let Some(x) = d.dirty.get_mut(a.node as usize) {
                *x = true;
            }
        }
    }
    if !cas.struct_dirty(doc, &slog, base, &mut d.dirty) {
        return whole(doc, Some(base), partial_refusal(), changes);
    }
    let dirty = d.dirty.iter().filter(|x| **x).count();
    if in_place {
        let mut s = match (kept, page) {
            (Some(s), _) => s,
            (None, Some(p)) => p.clone(),
            (None, None) => unreachable!(),
        };
        let gone: Vec<NodeId> = doc.struct_log[mark.1..].iter().map(|&(_, n)| n).collect();
        if cas.restyle_in_place(doc, &mut s, &d.dirty, &gone) {
            s.trim_share();
            return Restyled { styles: s, partial: true, in_place: true, why: "", changes, dirty };
        }
        // not done (left as it was): the walk over every element
        let mut styles = cas.compute_partial(doc, &s, &d.dirty);
        styles.trim_share();
        return Restyled { styles, partial: true, in_place: false, why: "", changes, dirty };
    }
    let mut styles = cas.compute_partial(doc, base, &d.dirty);
    styles.trim_share();
    Restyled { styles, partial: true, in_place: false, why: "", changes, dirty }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::{parse_stylesheet, selectors::State, ua, MediaEnv, Origin, RuleIndex};
    use alloc::string::String;
    use alloc::vec::Vec;

    const CSS: &str = r#"
        body { color: #111; font-size: 16px }
        .a { color: red } .b { font-size: 1.5em } .c { display: none } .d { margin: 3px }
        .a .b { color: blue } .a > .c { display: block; color: green }
        .b + .a { padding: 2px } .c ~ .d { border: 1px solid black }
        #x1 { width: 50px } #x2 .a { height: 20px } [data-on] { opacity: 0.5 } [title="t1"] { color: purple }
        li:first-child { font-weight: bold } li:nth-child(2n) { background: #eee } li:last-child { color: orange }
        div:empty { min-height: 3px } span:not(.a) { letter-spacing: 1px }
        .p::before { content: "*" } .q::after { content: attr(title) }
        :root { --v: 10px } .v { padding-left: var(--v) } .w { --v: 20px }
        ul li .a { text-transform: uppercase } .d:first-child { margin-top: 9px }
    "#;

    const HTML: &str = "<html><body><div id=top class=a><p class=b>one</p><p>two<span class=a>s</span></p><div class=d><span>x</span></div></div>\
        <ul><li>1</li><li class=b>2</li><li>3<span class=c>c</span></li><li><div class=d></div></li></ul>\
        <section><div class=w><div class=v>v</div></div><div title=t1 class=q></div><div></div></section></body></html>";

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    fn elements(doc: &Document) -> Vec<NodeId> {
        doc.descendants(doc.root).filter(|&n| doc.element(n).is_some()).collect()
    }

    /// One random DOM change of a script.
    fn mutate(doc: &mut Document, rng: &mut Rng, pool: &mut Vec<NodeId>) {
        let els = elements(doc);
        let body = doc.body();
        let pick = |rng: &mut Rng| els[rng.below(els.len())];
        // elements that may move / go (not html / body)
        let movable: Vec<NodeId> = els.iter().copied().filter(|&n| n != body && n != doc.document_element()).collect();
        match rng.below(11) {
            0 | 1 => {
                let n = pick(rng);
                let cls = ["a", "b", "c", "d", "p", "q", "v", "w"];
                let mut v: Vec<String> = doc.element(n).and_then(|e| e.attr("class")).unwrap_or("").split_ascii_whitespace().map(String::from).collect();
                let c = cls[rng.below(cls.len())];
                if let Some(i) = v.iter().position(|x| x == c) {
                    v.remove(i);
                } else {
                    v.push(String::from(c));
                }
                let s = v.join(" ");
                doc.set_attr(n, "class", &s);
            }
            2 => {
                let n = pick(rng);
                if rng.below(2) == 0 {
                    doc.set_attr(n, "data-on", "1");
                } else {
                    doc.remove_attr(n, "data-on");
                }
            }
            3 => {
                let n = pick(rng);
                match rng.below(3) {
                    0 => doc.set_attr(n, "title", "t1"),
                    1 => doc.set_attr(n, "title", "t2"),
                    _ => doc.remove_attr(n, "title"),
                }
            }
            4 => {
                let tags = ["div", "span", "li", "p"];
                let e = doc.create_element(tags[rng.below(tags.len())]);
                if rng.below(2) == 0 {
                    doc.set_attr(e, "class", ["a", "b", "c", "d", "p q", "v"][rng.below(6)]);
                }
                if rng.below(3) == 0 {
                    let t = doc.create_text("t");
                    doc.append_child(e, t);
                }
                let p = pick(rng);
                let kids: Vec<NodeId> = doc.children(p).collect();
                if kids.is_empty() || rng.below(2) == 0 {
                    doc.append_child(p, e);
                } else {
                    let b = kids[rng.below(kids.len())];
                    doc.insert_before(p, e, b);
                }
            }
            5 if !movable.is_empty() => {
                let n = movable[rng.below(movable.len())];
                doc.detach(n);
                pool.push(n);
            }
            6 if !movable.is_empty() => {
                let n = movable[rng.below(movable.len())];
                let to = pick(rng);
                if !doc.is_ancestor(n, to) {
                    doc.append_child(to, n);
                }
            }
            7 => {
                let n = pick(rng);
                match rng.below(3) {
                    0 => doc.set_attr(n, "id", "x1"),
                    1 => doc.set_attr(n, "id", "x2"),
                    _ => doc.remove_attr(n, "id"),
                }
            }
            8 => {
                let n = pick(rng);
                if rng.below(2) == 0 {
                    doc.set_attr(n, "style", "color: teal; font-size: 12px");
                } else {
                    doc.remove_attr(n, "style");
                }
            }
            9 if !pool.is_empty() => {
                let i = rng.below(pool.len());
                let n = pool.swap_remove(i);
                let to = pick(rng);
                if !doc.is_ancestor(n, to) && doc.node(n).parent == NONE {
                    doc.append_child(to, n);
                }
            }
            _ => {
                let n = pick(rng);
                let t = doc.create_text("more");
                doc.append_child(n, t);
            }
        }
    }

    /// A style with its custom properties as one flat map: a kept parent and a recomputed
    /// child build the same variables as another chain (`cascade_decls` shares a parent's map
    /// only within one pass) - the same values, which is what counts.
    fn norm(s: Option<&crate::css::style::ComputedStyle>) -> Option<(crate::css::style::ComputedStyle, alloc::collections::BTreeMap<String, Vec<crate::css::tokenizer::Tok>>)> {
        let s = s?;
        let mut flat = alloc::collections::BTreeMap::new();
        if let Some(c) = &s.custom {
            c.flatten_into(&mut flat);
        }
        let mut c = s.clone();
        c.custom = None;
        Some((c, flat.into_iter().map(|(k, v)| (k, (*v).clone())).collect()))
    }

    fn same(doc: &Document, got: &Styles, full: &Styles, what: &str) {
        assert_eq!(got.root_font, full.root_font, "{}: root font", what);
        for i in 0..doc.nodes.len() {
            let n = i as NodeId;
            assert_eq!(norm(got.nodes.get(i).cloned().flatten().as_deref()), norm(full.nodes.get(i).cloned().flatten().as_deref()), "{}: node {} <{}>", what, i, doc.tag(n));
            for (a, b, p) in [(&got.before, &full.before, "::before"), (&got.after, &full.after, "::after"), (&got.marker, &full.marker, "::marker")] {
                assert_eq!(norm(a.get(&n).map(|x| &**x)), norm(b.get(&n).map(|x| &**x)), "{}: {} of {} <{}>", what, p, i, doc.tag(n));
            }
        }
    }

    /// Random DOM changes in rounds; after each round the styles come from the last round's
    /// (marks, in place) or from the page's (every few rounds the page "restyles": the logs
    /// start again): every element's style must equal a whole cascade of the document.
    #[test]
    fn restyle_from_marks_matches_a_whole_cascade() {
        let env = MediaEnv { width: 1000.0, height: 800.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(CSS), Origin::Author, &env);
        let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
        let (mut in_place, mut partial, mut whole) = (0, 0, 0);
        // REFLOW_SEEDS=n for a longer run
        let seeds: u64 = std::env::var("REFLOW_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
        for seed in 1..=seeds {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut doc = crate::html::parse(HTML);
            let mut page = cas.compute(&doc);
            doc.attr_log.clear();
            doc.struct_log.clear();
            doc.log_full = false;
            let mut kept: Option<(Styles, (usize, usize))> = None;
            let mut pool = Vec::new();
            for round in 0..40 {
                for _ in 0..1 + rng.below(4) {
                    mutate(&mut doc, &mut rng, &mut pool);
                }
                let ip = rng.below(5) != 0;
                let r = match kept.take() {
                    Some((s, m)) => restyle(&cas, &mut doc, Prev::Kept(s, m), ip),
                    None => restyle(&cas, &mut doc, Prev::Page(&page), ip),
                };
                if r.in_place {
                    in_place += 1;
                } else if r.partial {
                    partial += 1;
                } else {
                    whole += 1;
                }
                let full = cas.compute(&doc);
                same(&doc, &r.styles, &full, &alloc::format!("seed {} round {} ({}{})", seed, round, if r.in_place { "in place" } else if r.partial { "partial" } else { "whole: " }, r.why));
                if round % 7 == 6 {
                    // the page's own restyle: it takes these styles, the logs start again
                    page = r.styles;
                    doc.attr_log.clear();
                    doc.struct_log.clear();
                    doc.log_full = false;
                } else {
                    kept = Some((r.styles, (doc.attr_log.len(), doc.struct_log.len())));
                }
            }
        }
        std::println!("restyles: {} in place, {} partial, {} whole", in_place, partial, whole);
        assert!(in_place > 1000, "in place too rarely: {}", in_place);
    }
}
