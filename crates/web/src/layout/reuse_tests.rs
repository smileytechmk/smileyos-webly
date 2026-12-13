//! S2 fuzzer: random DOM / class / text / attribute / picture edits; the layout that takes the last pass's boxes
//! over must equal a layout from nothing, box for box.

use super::tests::FracMeasure;
use super::*;
use crate::css::selectors::State;
use crate::css::style::Cascade;
use crate::css::{parse_stylesheet, MediaEnv, Origin, RuleIndex};
use alloc::collections::BTreeMap;
use alloc::format;
use core::cell::RefCell;

const CSS: &str = "body{margin:4px} .w{width:55%} .h{display:none} .f{float:left;width:80px} .fr{float:right;width:60px;height:30px} \
.p{padding:7px 3px} .big{font-size:24px} .c{color:red;background:#eef} .abs{position:absolute;top:3px;left:5px;width:50px} \
.fix{position:fixed;bottom:4px;right:6px} .rel{position:relative} .fl{display:flex} .wr{flex-wrap:wrap} .col{flex-direction:column} \
.ib{display:inline-block} .nw{white-space:nowrap} .ov{overflow:hidden} .mt{margin-top:13px} .g{display:grid;grid-template-columns:1fr 2fr} \
.mid{vertical-align:middle} .bot{vertical-align:bottom} .mc{column-count:2} .pc{height:50%} .bb{box-sizing:border-box;border:3px solid} \
.ta{text-align:center} .lh{line-height:2} .grow{flex:1} .bf::before{content:'[' counter(x) ']'} .ci{counter-increment:x} \
.cl{clear:both} .ell{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;width:90px} .mh{min-height:120px} .fr2{float:right} \
.ls{letter-spacing:2px} .up{text-transform:uppercase} .tbl{display:table} .row{display:table-row} .cell{display:table-cell;padding:2px} \
.mb{margin-bottom:17px} .pt{padding-top:1px}";

const CLASSES: [&str; 46] = [
    "w", "h", "f", "fr", "p", "big", "c", "abs", "fix", "rel", "fl", "wr", "col", "ib", "nw", "ov", "mt", "g", "mid", "bot", "mc", "pc", "bb", "ta", "lh", "grow",
    "bf", "ci", "cl", "ell", "mh", "fr2", "ls", "up", "tbl", "row", "cell", "mb", "pt", "p", "f", "h", "abs", "ib", "fl", "big",
];

const PAGES: [&str; 3] = [
    "<div id=hdr class=fl><div id=logo class=ib>Logo</div><div id=nav class='grow ta'>Home About Contact</div></div>\
<div id=main class=rel>\
<div id=side class=f>side text here and more</div>\
<p id=p1>Lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt</p>\
<p id=p2>Second <b id=b1>bold words</b> and <span id=s1 class=ib>inline block</span> text <img id=i1 src=a.png> end</p>\
<div id=card class='ov p'><h3 id=h3>Card</h3><p id=p3>Card text that wraps a few times inside the card box</p><span id=badge class=abs>new</span></div>\
<ul id=ul><li id=li1 class='ci bf'>one</li><li id=li2 class=ci>two two</li><li id=li3 class='ci bf'>three</li></ul>\
<table id=t><tr><td id=td1 class=mid>a cell</td><td id=td2>b<br>c<br>d</td></tr><tr><td id=td3 colspan=2>wide cell text</td></tr></table>\
<div id=gr class=g><div id=g1>g one</div><div id=g2>g two longer</div><div id=g3>g3</div></div>\
<div id=mc class=mc><p id=m1>column text one two three four five six seven eight nine ten eleven</p></div>\
<div id=fx class='fl wr'><div id=fx1 class=grow>flex a</div><div id=fx2>flex b item</div><div id=fx3 style='width:200px'>flex c</div></div>\
<div id=ph style='height:200px'><div id=pc class=pc>half height</div></div>\
</div><div id=ft class=fr>foot</div><p id=last>last paragraph after the float <input id=in1 type=submit value=Go></p>",
    "<div id=wrap class=ov><div id=a1 class=ib>one</div> <div id=a2 class=ib><p id=a2p>two inside</p></div> <span id=a3>three <i id=a3i>four</i></span>\
<div id=a4 class=f><img id=i2 src=b.png width=40></div><p id=a5>text beside the float that goes on and on for a while</p>\
<div id=a6 class=cl>cleared</div><div id=a7 class='fl col'><div id=a71>c1</div><div id=a72 class=grow>c2 grows</div></div>\
<div id=a8 class='tbl'><div id=a81 class=row><div id=a811 class='cell mid'>x</div><div id=a812 class='cell bot'>y<br>yy<br>yyy</div></div></div>\
<div id=a9 class=rel><div id=a91 class=abs>abs one</div><div id=a92>normal <span id=a93 class=abs>abs two</span></div></div>\
<div id=a10 class=fix>fixed box</div><p id=a11 class=ell>this is a long line that is cut with an ellipsis</p></div>\
<div id=after>after wrap <b id=ab>bold</b> <img id=i3 src=c.png> tail</div>",
    "<article id=art><h1 id=t1>Title of the page</h1><p id=q1 class=lh>A paragraph with <a id=lk href=#>a link</a>, <code id=cd>code</code> and more words to wrap the line</p>\
<div id=cols class=fl><div id=c1 class='grow p'><p id=c1p>left column text left column text</p></div><div id=c2 class='grow ov'><p id=c2p>right column</p><div id=c2f class=fr2>fl</div></div></div>\
<ol id=ol><li id=o1>first</li><li id=o2>second <ul id=sub><li id=s11>nested a</li><li id=s12>nested b</li></ul></li><li id=o3>third</li></ol>\
<div id=bx class='bb mh'><div id=bx1 class=pc>in a min height</div></div>\
<section id=sec class=g><div id=sg1 class=c>a</div><div id=sg2>b b b b b b b b b b b b b b</div><div id=sg3 class=ib>c</div><div id=sg4>d</div></section>\
<p id=pend>end <span id=pe1 class='ib ov'>ib ov</span> <span id=pe2 class=up>upper</span> <span id=pe3 class=ls>spaced</span></p></article>",
];

struct Imgs(RefCell<BTreeMap<String, Option<(u32, u32)>>>);

impl ImageInfo for Imgs {
    fn natural_size(&self, url: &str) -> Option<(u32, u32)> {
        self.0.borrow().get(url).copied().flatten()
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const WORDS: [&str; 12] = ["alpha", "be", "gamma", "delta", "e", "zeta-long-word", "eta", "theta", "io", "kappa", "lambda", "mu"];

fn elements(doc: &Document) -> Vec<NodeId> {
    doc.descendants(doc.root).filter(|&n| doc.element(n).is_some() && !doc.is_tag(n, "html") && !doc.is_tag(n, "head") && !doc.is_tag(n, "body")).collect()
}

fn texts_of(doc: &Document) -> Vec<NodeId> {
    doc.descendants(doc.root).filter(|&n| matches!(doc.node(n).data, crate::dom::NodeData::Text(_))).collect()
}

/// One random edit; returns what it did.
fn edit(doc: &mut Document, imgs: &Imgs, rng: &mut Rng) -> String {
    let els = elements(doc);
    if els.is_empty() {
        return String::from("nothing");
    }
    let el = els[rng.below(els.len())];
    match rng.below(12) {
        0..=3 => {
            let c = CLASSES[rng.below(CLASSES.len())];
            let has = doc.element(el).map(|e| e.has_class(c)).unwrap_or(false);
            let mut list: Vec<String> = doc.element(el).map(|e| e.classes.clone()).unwrap_or_default();
            if has {
                list.retain(|x| x != c);
            } else {
                list.push(String::from(c));
            }
            let v = list.join(" ");
            doc.set_attr(el, "class", &v);
            format!("class of <{}> = '{}'", doc.tag(el), v)
        }
        4 | 5 => {
            let ts = texts_of(doc);
            if ts.is_empty() {
                return String::from("no text");
            }
            let t = ts[rng.below(ts.len())];
            let mut s = match &doc.node(t).data {
                crate::dom::NodeData::Text(x) => x.clone(),
                _ => String::new(),
            };
            if rng.below(2) == 0 && s.len() > 3 {
                let cut = rng.below(s.len());
                let cut = (0..=cut).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
                s.truncate(cut);
            } else {
                s.push(' ');
                s.push_str(WORDS[rng.below(WORDS.len())]);
            }
            doc.set_text(t, &s);
            format!("text = '{}'", s)
        }
        6 => {
            let tag = ["p", "span", "div", "b"][rng.below(4)];
            let n = doc.create_element(tag);
            let t = doc.create_text(WORDS[rng.below(WORDS.len())]);
            doc.append_child(n, t);
            if rng.below(3) == 0 {
                let c = CLASSES[rng.below(CLASSES.len())];
                doc.set_attr(n, "class", c);
            }
            if rng.below(2) == 0 {
                doc.append_child(el, n);
                format!("<{}> appended to <{}>", tag, doc.tag(el))
            } else {
                let p = doc.node(el).parent;
                if p == NONE {
                    return String::from("no parent");
                }
                doc.insert_before(p, n, el);
                format!("<{}> before <{}>", tag, doc.tag(el))
            }
        }
        7 => {
            if els.len() < 6 {
                return String::from("kept");
            }
            let tag = String::from(doc.tag(el));
            doc.detach(el);
            format!("<{}> removed", tag)
        }
        8 => {
            if rng.below(3) == 0 {
                doc.remove_attr(el, "style");
                format!("style of <{}> removed", doc.tag(el))
            } else {
                let v = match rng.below(4) {
                    0 => format!("width:{}px", 40 + rng.below(300)),
                    1 => format!("height:{}px", 10 + rng.below(80)),
                    2 => format!("margin-left:{}px", rng.below(40)),
                    _ => format!("padding:{}%", rng.below(8)),
                };
                doc.set_attr(el, "style", &v);
                format!("style of <{}> = {}", doc.tag(el), v)
            }
        }
        9 => {
            let u = ["a.png", "b.png", "c.png"][rng.below(3)];
            let v = match rng.below(4) {
                0 => None,
                1 => Some((100, 40)),
                2 => Some((30, 90)),
                _ => Some((64, 64)),
            };
            imgs.0.borrow_mut().insert(String::from(u), v);
            format!("picture {} = {:?}", u, v)
        }
        10 => {
            let imgs_els: Vec<NodeId> = els.iter().copied().filter(|&n| doc.is_tag(n, "img") || doc.is_tag(n, "input")).collect();
            if imgs_els.is_empty() {
                return String::from("no img");
            }
            let n = imgs_els[rng.below(imgs_els.len())];
            if doc.is_tag(n, "input") {
                let v = WORDS[rng.below(WORDS.len())];
                if rng.below(2) == 0 {
                    doc.set_attr(n, "value", v);
                } else if let Some(e) = doc.element_mut(n) {
                    e.value = Some(String::from(v));
                }
                format!("input value {}", v)
            } else {
                let w = 10 + rng.below(120);
                doc.set_attr(n, "width", &format!("{}", w));
                format!("img width {}", w)
            }
        }
        _ => {
            // moves an element elsewhere
            let other = els[rng.below(els.len())];
            if other == el || doc.descendants(el).any(|d| d == other) {
                return String::from("no move");
            }
            doc.detach(el);
            doc.append_child(other, el);
            format!("<{}> moved into <{}>", doc.tag(el), doc.tag(other))
        }
    }
}

use super::reuse::{diff_layouts as diff, near_px as near};

fn index(doc: &Document, width: f32, height: f32) -> (RuleIndex, MediaEnv) {
    let env = MediaEnv { width, height, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
    idx.add_sheet(&parse_stylesheet(CSS), Origin::Author, &env);
    let _ = doc;
    (idx, env)
}

fn fuzz(page: usize, seed: u64, steps: usize, frac: bool) -> (u32, u32) {
    let mut doc = crate::html::parse(PAGES[page]);
    let imgs = Imgs(RefCell::new(BTreeMap::new()));
    imgs.0.borrow_mut().insert(String::from("a.png"), Some((100, 40)));
    let mut rng = Rng(seed | 1);
    let measure: &dyn TextMeasure = if frac { &FracMeasure } else { &MonoMeasure };
    let (width, mut height) = (800.0f32, 600.0f32);
    let (idx, env) = index(&doc, width, height);
    let mut styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    let mut prev = layout(&doc, &styles, measure, &imgs, Viewport { width, height });
    let (mut taken, mut all) = (0u32, 0u32);
    let _ = reuse::stats_take();
    for step in 0..steps {
        let what = if rng.below(9) == 0 {
            height = if height > 650.0 { 600.0 } else { 700.0 };
            format!("viewport height {}", height)
        } else {
            edit(&mut doc, &imgs, &mut rng)
        };
        let (idx, env) = index(&doc, width, height);
        let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
        // half the passes keep unchanged styles (the same Rc), half compute all of them again
        styles = if rng.below(2) == 0 { cas.compute_reusing(&doc, Some(&styles)) } else { cas.compute(&doc) };
        let vp = Viewport { width, height };
        let got = layout_reusing(&doc, &styles, measure, &imgs, vp, Some(&prev));
        let (_, boxes, total, _, _) = reuse::stats_take();
        taken += boxes;
        all += total;
        let full = layout(&doc, &styles, measure, &imgs, vp);
        let _ = reuse::stats_take();
        if let Some(d) = diff(&doc, &got, &full) {
            panic!("page {} seed {} step {} ({}){}: {}", page, seed, step, what, if frac { " frac" } else { "" }, d);
        }
        prev = got;
    }
    (taken, all)
}

#[test]
fn reused_layout_equals_full_layout() {
    let (mut taken, mut all) = (0u64, 0u64);
    for page in 0..PAGES.len() {
        for seed in 1..=12u64 {
            for frac in [false, true] {
                let (t, a) = fuzz(page, seed * 7919 + page as u64, 120, frac);
                taken += t as u64;
                all += a as u64;
            }
        }
    }
    // most passes change little: most boxes come from the pass before
    assert!(taken * 100 / all.max(1) > 20, "only {} of {} boxes taken over", taken, all);
}

/// `FUZZ_SEEDS=200 FUZZ_STEPS=400 cargo test --release --features render --lib reuse_fuzz_long -- --ignored`
#[test]
#[ignore]
fn reuse_fuzz_long() {
    let seeds: u64 = option_env!("FUZZ_SEEDS").map(|v| v.parse().unwrap()).unwrap_or(100);
    let steps: usize = option_env!("FUZZ_STEPS").map(|v| v.parse().unwrap()).unwrap_or(300);
    let (mut taken, mut all) = (0u64, 0u64);
    for page in 0..PAGES.len() {
        for seed in 1..=seeds {
            for frac in [false, true] {
                let (t, a) = fuzz(page, seed * 104729 + 13 * page as u64, steps, frac);
                taken += t as u64;
                all += a as u64;
            }
        }
    }
    std::println!("{} of {} boxes taken over ({}%)", taken, all, taken * 100 / all.max(1));
}

/// Every address the layout asks a picture size for.
struct Asked(RefCell<Vec<String>>);

impl ImageInfo for Asked {
    fn natural_size(&self, url: &str) -> Option<(u32, u32)> {
        self.0.borrow_mut().push(String::from(url));
        None
    }
}

/// An inline `<svg>` keeps its markup where a picture keeps its address: the layout must never ask the host
/// for the size of that "address" (the host would download it: web-speed-4 B1).
#[test]
fn inline_svg_markup_is_never_asked_as_a_picture() {
    let mut doc = crate::html::parse(
        "<p>icon <svg id=s width=24 height=24 viewBox='0 0 24 24'><path d='M3 12l9-9 9 9'/></svg> and a photo <img id=i src=a.png></p>",
    );
    let asked = Asked(RefCell::new(Vec::new()));
    let (idx, env) = index(&doc, 800.0, 600.0);
    let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
    let styles = cas.compute(&doc);
    let vp = Viewport { width: 800.0, height: 600.0 };
    let a = layout(&doc, &styles, &MonoMeasure, &asked, vp);
    // a second pass that takes the first one's boxes (it signs and compares them)
    let p = doc.descendants(doc.root).find(|&n| doc.is_tag(n, "p")).unwrap();
    doc.set_attr(p, "class", "c");
    let styles = cas.compute_reusing(&doc, Some(&styles));
    let _ = layout_reusing(&doc, &styles, &MonoMeasure, &asked, vp, Some(&a));
    let list = asked.0.borrow();
    assert!(list.iter().any(|u| u == "a.png"), "the photo's size is asked for: {:?}", list);
    assert!(list.iter().all(|u| u == "a.png"), "only the photo's address is asked for: {:?}", list);
}

#[test]
fn nothing_changed_takes_everything() {
    let doc = crate::html::parse(PAGES[0]);
    let imgs = Imgs(RefCell::new(BTreeMap::new()));
    let (idx, env) = index(&doc, 800.0, 600.0);
    let styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    let vp = Viewport { width: 800.0, height: 600.0 };
    let a = layout(&doc, &styles, &MonoMeasure, &imgs, vp);
    let _ = reuse::stats_take();
    let b = layout_reusing(&doc, &styles, &MonoMeasure, &imgs, vp, Some(&a));
    let (subtrees, boxes, total, clean, _) = reuse::stats_take();
    assert_eq!(clean, total, "every box is the same");
    // the floats at the body's level reach the root's lines: the root and body are laid out, the rest is taken
    assert!(subtrees >= 1 && boxes * 100 / total > 50, "{} subtrees, {} of {} boxes taken", subtrees, boxes, total);
    assert!(diff(&doc, &b, &a).is_none());
}

#[test]
#[ignore]
fn repro() {
    let page: usize = option_env!("RP").map(|v| v.parse().unwrap()).unwrap_or(0);
    let seed: u64 = option_env!("RS").map(|v| v.parse().unwrap()).unwrap_or(79190);
    let steps: usize = option_env!("RN").map(|v| v.parse().unwrap()).unwrap_or(103);
    let frac = option_env!("RF").is_some();
    let mut doc = crate::html::parse(PAGES[page]);
    let imgs = Imgs(RefCell::new(BTreeMap::new()));
    imgs.0.borrow_mut().insert(String::from("a.png"), Some((100, 40)));
    let mut rng = Rng(seed | 1);
    let measure: &dyn TextMeasure = if frac { &FracMeasure } else { &MonoMeasure };
    let (width, mut height) = (800.0f32, 600.0f32);
    let (idx, env) = index(&doc, width, height);
    let mut styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    let mut prev = layout(&doc, &styles, measure, &imgs, Viewport { width, height });
    for step in 0..steps {
        let what = if rng.below(9) == 0 {
            height = if height > 650.0 { 600.0 } else { 700.0 };
            format!("viewport height {}", height)
        } else {
            edit(&mut doc, &imgs, &mut rng)
        };
        let (idx, env) = index(&doc, width, height);
        let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
        styles = if rng.below(2) == 0 { cas.compute_reusing(&doc, Some(&styles)) } else { cas.compute(&doc) };
        let vp = Viewport { width, height };
        let got = layout_reusing(&doc, &styles, measure, &imgs, vp, Some(&prev));
        let full = layout(&doc, &styles, measure, &imgs, vp);
        std::println!("step {}: {}", step, what);
        if step + 1 == steps {
            // the pairing this pass made
            let mut cx = LayoutCtx { doc: &doc, measure, images: &imgs, vw: vp.width, vh: vp.height, boxes: Vec::new(), pending_abs: Vec::new(), root_font: styles.root_font, steps: 0, words: Default::default(), reuse: None, gen: Default::default() };
            let root = build::build_tree(&mut cx, &styles).unwrap();
            reuse::sign(&mut cx);
            let r = reuse::Reuse::new(&mut cx, root, &prev).unwrap();
            for i in 0..cx.boxes.len() {
                let (o, c, f) = r.debug(i);
                if o != u32::MAX {
                    let ob = &prev.boxes[o as usize];
                    std::println!("pair {} -> {} clean {} fo {} | old node {} kind {:?} intr {:?} rec {:?} | new intr {:?}", i, o, c, f, ob.node, ob.kind, ob.intrinsic, ob.rec.map(|x| (x.key.cw, x.out)), cx.boxes[i].intrinsic);
                } else {
                    std::println!("pair {} -> none", i);
                }
            }
        }
        if step + 1 == steps || diff(&doc, &got, &full).is_some() {
            std::println!("DIFF {:?}", diff(&doc, &got, &full));
            for i in 0..full.boxes.len() {
                let (a, b) = (&got.boxes[i], &full.boxes[i]);
                for (k, (l, m)) in a.lines.iter().zip(b.lines.iter()).enumerate() {
                    if !near(l.y, m.y) || !near(l.baseline, m.baseline) || !near(l.h, m.h) {
                        std::println!("LINEDIFF box {} line {}: got y {} h {} bl {} | full y {} h {} bl {} | runs {:?}", i, k, l.y, l.h, l.baseline, m.y, m.h, m.baseline, l.runs.iter().map(|r| r.text.clone()).collect::<Vec<_>>());
                    }
                }
                if a.laid_out && (!near(a.baseline, b.baseline) || !near(a.y, b.y) || !near(a.h, b.h)) {
                    std::println!("BOXDIFF box {}: got y {} h {} bl {} | full y {} h {} bl {}", i, a.y, a.h, a.baseline, b.y, b.h, b.baseline);
                }
            }
            for (i, b) in full.boxes.iter().enumerate() {
                let n = b.node;
                let el = if n != NONE && doc.element(n).is_some() { n } else if n != NONE { doc.node(n).parent } else { NONE };
                let desc = if el != NONE { format!("<{}#{} .{}>", doc.tag(el), doc.element(el).map(|e| e.id.clone()).unwrap_or_default(), doc.element(el).map(|e| e.classes.join(".")).unwrap_or_default()) } else { String::from("anon") };
                let g = &got.boxes[i];
                std::println!("{:3} p{:3} {:30} {:?} full ({},{} {}x{} L{}) got ({},{} {}x{} L{}) rec {:?} lines {}/{}", i, b.parent as i64, desc, tag(&b.kind), b.x, b.y, b.w, b.h, b.laid_out as u8, g.x, g.y, g.w, g.h, g.laid_out as u8, g.rec.map(|r| (r.cx0, r.cy0)), b.lines.len(), g.lines.len());
            }
            break;
        }
        prev = got;
    }
}

fn tag(k: &Kind) -> &'static str {
    match k {
        Kind::Text(_) => "T",
        Kind::Inline => "I",
        Kind::Block => "B",
        Kind::Flex => "F",
        Kind::Replaced(_) => "R",
        Kind::Table => "Tb",
        Kind::Cell => "C",
        _ => "o",
    }
}
