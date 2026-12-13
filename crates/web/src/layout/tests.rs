use super::*;
use crate::css::selectors::State;
use crate::css::style::Cascade;
use crate::css::{parse_stylesheet, MediaEnv, Origin, RuleIndex};

pub fn run(html: &str, css: &str, width: f32) -> (Document, LayoutResult) {
    let (doc, _, r) = run_styles(html, css, width);
    (doc, r)
}

pub fn run_styles(html: &str, css: &str, width: f32) -> (Document, crate::css::style::Styles, LayoutResult) {
    let doc = crate::html::parse(html);
    let env = MediaEnv { width, height: 600.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
    idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
    for s in doc.descendants(doc.root).filter(|&n| doc.is_tag(n, "style")).collect::<Vec<_>>() {
        idx.add_sheet(&parse_stylesheet(&doc.text_content(s)), Origin::Author, &env);
    }
    let styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    let r = layout(&doc, &styles, &MonoMeasure, &NoImages, Viewport { width, height: 600.0 });
    (doc, styles, r)
}

fn rect(d: &Document, r: &LayoutResult, id: &str) -> (f32, f32, f32, f32) {
    r.rect_of(d.get_element_by_id(id)).unwrap_or_else(|| panic!("no rect for {}", id))
}

fn texts(r: &LayoutResult) -> Vec<(i32, i32, String)> {
    r.list.items.iter().filter_map(|i| match i {
        Item::Text { x, y, text, .. } => Some((*x, *y, String::from(&**text))),
        _ => None,
    }).collect()
}

#[test]
fn block_widths_and_margins() {
    let (d, r) = run("<div id=a>x</div><div id=b style='width:200px;margin:0 auto'>y</div><p id=p>z</p>", "body{margin:10px}", 800.0);
    assert_eq!(rect(&d, &r, "a"), (10.0, 10.0, 780.0, 16.0 * 1.2));
    let b = rect(&d, &r, "b");
    assert_eq!(b.0, 300.0);
    assert_eq!(b.2, 200.0);
    let p = rect(&d, &r, "p");
    assert_eq!(p.1, b.1 + b.3 + 16.0);
}

#[test]
fn text_wraps() {
    // MonoMeasure: 8px per char at 16px
    let (_, r) = run("<div style='width:100px'>aaaa bbbb cccc dddd</div>", "body{margin:0}", 800.0);
    let t = texts(&r);
    assert_eq!(t.len(), 2, "{:?}", t);
    assert_eq!(t[0].2, "aaaa bbbb");
    assert_eq!(t[1].2, "cccc dddd");
    assert!(t[1].1 > t[0].1);
}

#[test]
fn inline_elements_and_links() {
    let (d, r) = run("<p id=p>Hello <a href='/x' id=l>world</a> and <b>bold</b></p>", "body{margin:0}", 800.0);
    let t = texts(&r);
    assert_eq!(t.len(), 4, "{:?}", t);
    let link = r.list.items.iter().find_map(|i| match i {
        Item::Text { text, link, .. } if &**text == "world" => Some(*link),
        _ => None,
    });
    assert_eq!(link, Some(d.get_element_by_id("l")));
    let l = rect(&d, &r, "l");
    assert!(l.0 > 40.0 && l.2 > 30.0);
}

#[test]
fn floats_and_clear() {
    let (d, r) = run(
        "<div id=f style='float:left;width:100px;height:50px'></div><p id=p style='margin:0'>text</p><div id=c style='clear:both'>c</div>",
        "body{margin:0}",
        400.0,
    );
    let t = texts(&r);
    assert_eq!(t[0].0, 100, "text should start right of the float: {:?}", t);
    let c = rect(&d, &r, "c");
    assert_eq!(c.1, 50.0);
}

#[test]
fn float_after_inline_content_goes_beside_it() {
    // like browsers: a left float met after inline content on the same line sits at the
    // line's top and the inline content moves right (Facebook's profile tabs + "More")
    let (d, r) = run(
        "<div style='width:400px'><span id=m style='display:inline-block;width:50px;height:20px'></span><a id=a style='float:left;width:60px;height:30px'></a><a id=b style='float:left;width:70px;height:30px'></a></div>",
        "body{margin:0}",
        800.0,
    );
    let (m, a, b) = (rect(&d, &r, "m"), rect(&d, &r, "a"), rect(&d, &r, "b"));
    assert_eq!((a.0, a.1), (0.0, 0.0), "first float on the line's top-left");
    assert_eq!((b.0, b.1), (60.0, 0.0), "second float beside it");
    assert_eq!(m.0, 130.0, "the inline box moved past the floats");
    // a float that does not fit beside the line goes under it
    let (d, r) = run(
        "<div style='width:100px'><span id=m style='display:inline-block;width:80px;height:20px'></span><a id=a style='float:left;width:60px;height:30px'></a></div>",
        "body{margin:0}",
        800.0,
    );
    let (m, a) = (rect(&d, &r, "m"), rect(&d, &r, "a"));
    assert_eq!(m.0, 0.0);
    assert!(a.1 >= m.1 + m.3 - 0.5, "float below the full line: {:?} {:?}", a, m);
}

#[test]
fn flex_row() {
    let (d, r) = run(
        "<div style='display:flex;width:300px;gap:10px'><div id=a style='flex:1'>a</div><div id=b style='width:100px'>b</div><div id=c style='flex:1'>c</div></div>",
        "body{margin:0}",
        800.0,
    );
    let (a, b, c) = (rect(&d, &r, "a"), rect(&d, &r, "b"), rect(&d, &r, "c"));
    assert_eq!(a.2, 90.0);
    assert_eq!(b.0, 100.0);
    assert_eq!(c.0, 210.0);
    assert_eq!(c.2, 90.0);
    assert_eq!(a.3, b.3);
}

#[test]
fn flex_justify_center_column() {
    let (d, r) = run(
        "<div style='display:flex;justify-content:space-between;align-items:center;width:200px;height:100px'><span id=a>ab</span><span id=b>cd</span></div>",
        "body{margin:0}",
        800.0,
    );
    let (a, b) = (rect(&d, &r, "a"), rect(&d, &r, "b"));
    assert_eq!(a.0, 0.0);
    assert_eq!(b.0 + b.2, 200.0);
    assert!(a.1 > 30.0);
}

#[test]
fn flex_column_min_height_grows_items() {
    // CSS Flexbox §9.2 step 4: with height:auto the main size is the content clamped by
    // min/max-height, and items flex into it (the "sticky footer" layout facebook.com uses)
    let (d, r) = run(
        "<div id=c style='display:flex;flex-direction:column;min-height:300px'><div id=a style='flex-grow:1'>a</div><div id=f style='height:20px'>f</div></div>",
        "body{margin:0}",
        800.0,
    );
    let (c, a, f) = (rect(&d, &r, "c"), rect(&d, &r, "a"), rect(&d, &r, "f"));
    assert_eq!(c.3, 300.0);
    assert_eq!(a.3, 280.0);
    assert_eq!(f.1, 280.0, "footer at the bottom");
    // max-height caps the content size; items shrink into it
    let (d, r) = run(
        "<div id=c style='display:flex;flex-direction:column;max-height:50px'><div id=a style='flex-basis:40px'>a</div><div id=b style='flex-basis:40px'>b</div></div>",
        "body{margin:0}",
        800.0,
    );
    let (c, a, b) = (rect(&d, &r, "c"), rect(&d, &r, "a"), rect(&d, &r, "b"));
    assert_eq!(c.3, 50.0);
    assert_eq!(a.3 + b.3, 50.0);
    // no limits: content height, items keep their sizes
    let (d, r) = run(
        "<div id=c style='display:flex;flex-direction:column'><div id=a style='flex-grow:1;height:30px'>a</div></div>",
        "body{margin:0}",
        800.0,
    );
    assert_eq!(rect(&d, &r, "c").3, 30.0);
    assert_eq!(rect(&d, &r, "a").3, 30.0);
}

#[test]
fn flex_row_min_height_stretches_line() {
    // §9.4 step 8: a single-line container's line is as tall as its min-height
    let (d, r) = run(
        "<div id=c style='display:flex;min-height:100px'><div id=a>a</div><div id=b style='align-self:flex-end'>b</div></div>",
        "body{margin:0}",
        800.0,
    );
    let (c, a, b) = (rect(&d, &r, "c"), rect(&d, &r, "a"), rect(&d, &r, "b"));
    assert_eq!(c.3, 100.0);
    assert_eq!(a.3, 100.0, "stretched to the line");
    assert_eq!(b.1 + b.3, 100.0, "flex-end sits at the bottom");
}

#[test]
fn logical_border_longhands() {
    use crate::css::style::BorderStyle;
    let (d, s, _) = run_styles(
        "<div id=a style='border-inline-start:2px solid red;border-block-end:3px dashed'></div><div id=b style='border:1px solid;border-inline-end-width:0;border-block-start-style:none'></div>",
        "body{margin:0}",
        800.0,
    );
    let a = s.get(d.get_element_by_id("a")).unwrap();
    assert_eq!(a.border_width[3], 2.0);
    assert_eq!(a.border_style[3], BorderStyle::Solid);
    assert!(a.border_color[3].is_some());
    assert_eq!(a.border_width[2], 3.0);
    assert_eq!(a.border_style[2], BorderStyle::Dashed);
    assert_eq!(a.border(1), 0.0, "untouched sides stay borderless");
    let b = s.get(d.get_element_by_id("b")).unwrap();
    assert_eq!(b.border_width[1], 0.0);
    assert_eq!(b.border(0), 0.0, "style none hides the top border");
    assert_eq!(b.border(3), 1.0);
}

#[test]
fn grid_columns() {
    let (d, r) = run(
        "<div style='display:grid;grid-template-columns:repeat(3,1fr);gap:10px;width:320px'><div id=a>1</div><div id=b>2</div><div id=c>3</div><div id=e>4</div></div>",
        "body{margin:0}",
        800.0,
    );
    let (a, b, e) = (rect(&d, &r, "a"), rect(&d, &r, "b"), rect(&d, &r, "e"));
    assert_eq!(a.2, 100.0);
    assert_eq!(b.0, 110.0);
    assert_eq!(e.0, 0.0);
    assert!(e.1 > a.1);
}

#[test]
fn table_columns() {
    let (d, r) = run(
        "<table id=t style='border-spacing:0'><tr><td id=a>aa</td><td id=b>bbbbbb</td></tr><tr><td id=c colspan=2>cccccccccccccc</td></tr></table>",
        "body{margin:0} td{padding:0}",
        800.0,
    );
    let (a, b, c, t) = (rect(&d, &r, "a"), rect(&d, &r, "b"), rect(&d, &r, "c"), rect(&d, &r, "t"));
    assert!(b.0 >= a.0 + a.2 - 0.5);
    assert_eq!(c.2, t.2);
    assert!(t.2 >= 14.0 * 8.0);
    assert!(c.1 > a.1);
}

#[test]
fn absolute_positioning() {
    let (d, r) = run(
        "<div style='position:relative;width:300px;height:200px;margin:20px'><div id=a style='position:absolute;right:10px;bottom:10px;width:50px;height:20px'></div></div>",
        "body{margin:0}",
        800.0,
    );
    let a = rect(&d, &r, "a");
    assert_eq!((a.0, a.1), (20.0 + 300.0 - 10.0 - 50.0, 20.0 + 200.0 - 10.0 - 20.0));
}

#[test]
fn inline_block_and_centering() {
    let (d, r) = run(
        "<div style='text-align:center;width:400px'><span id=a style='display:inline-block;width:100px;height:30px'></span></div>",
        "body{margin:0}",
        800.0,
    );
    let a = rect(&d, &r, "a");
    assert_eq!(a.0, 150.0);
    assert_eq!(a.3, 30.0);
}

#[test]
fn list_markers() {
    let (_, r) = run("<ol><li>one<li>two</ol><ul><li>x</ul>", "", 800.0);
    let t = texts(&r);
    assert!(t.iter().any(|x| x.2 == "1."));
    assert!(t.iter().any(|x| x.2 == "2."));
    assert!(r.list.items.iter().any(|i| matches!(i, Item::Bullet { .. })));
}

#[test]
fn fixed_goes_to_fixed_list() {
    let (_, r) = run("<div style='position:fixed;top:0;left:0;background:red;width:10px;height:10px'></div><p>x</p>", "", 800.0);
    assert!(!r.list.fixed.is_empty());
}

#[test]
fn z_index_order() {
    let (_, r) = run(
        "<div style='position:relative;z-index:2;background:rgb(1,1,1);height:10px'></div><div style='position:relative;z-index:1;background:rgb(2,2,2);height:10px'></div>",
        "",
        800.0,
    );
    let colors: Vec<u8> = r.list.items.iter().filter_map(|i| match i {
        Item::Rect { color, .. } => Some(color.r),
        _ => None,
    }).collect();
    let p1 = colors.iter().position(|&c| c == 1).unwrap();
    let p2 = colors.iter().position(|&c| c == 2).unwrap();
    assert!(p2 < p1);
}

#[test]
fn abs_box_in_relaid_flex_item_keeps_static_position() {
    // react.dev Sandpack: a flex item laid out several times queued its absolute iframe
    // each time and every pass moved it again (page ended up 2-4x too tall)
    let html = "<div style='height:3000px'>tall</div><div style='display:flex;flex-wrap:wrap'><div style='height:400px;width:300px'>editor</div><div style='display:flex;flex-direction:column;position:relative;flex:1'><div style='position:relative;height:100%'><div id=rel style='position:relative'><iframe id=f style='position:absolute;height:15px;width:100px'></iframe></div></div></div></div><p>end</p>";
    let (d, r) = run(html, "body{margin:0}", 800.0);
    let rel = rect(&d, &r, "rel");
    let f = rect(&d, &r, "f");
    assert_eq!(f.1, rel.1);
    let root = &r.boxes[r.root];
    assert!(r.height <= root.y + root.h + 1.0, "page height {} vs root bottom {}", r.height, root.y + root.h);
}

#[test]
fn opacity_zero_keeps_rects_paints_nothing() {
    // reveal-on-scroll pages: `.reveal { opacity: 0 }` must still have boxes (IntersectionObserver
    // via getBoundingClientRect) and must not paint; positioned children of it neither
    let (d, r) = run(
        "<div id=a class=reveal style='height:50px'>hidden <span id=s style='position:absolute;top:5px'>abs</span></div><div id=b>shown</div><div id=f class=reveal style='position:fixed;top:0;height:20px'>fx</div>",
        "body{margin:0} .reveal{opacity:0}",
        800.0,
    );
    assert_eq!(rect(&d, &r, "a").3, 50.0);
    assert!(r.rect_of(d.get_element_by_id("s")).is_some(), "positioned child of an opacity:0 box has a rect");
    assert_eq!(rect(&d, &r, "b").1, 50.0);
    assert!(r.list.fixed_rects.iter().any(|(n, ..)| *n == d.get_element_by_id("f")), "fixed opacity:0 box in fixed_rects");
    let t = texts(&r);
    assert_eq!(t.len(), 1, "{:?}", t);
    assert_eq!(t[0].2, "shown");
    assert!(r.list.fixed.is_empty(), "nothing painted for the hidden fixed box");
}

#[test]
fn repaint_only_swaps_styles_without_relayout() {
    let html = "<div id=w><section id=a class=reveal><p>one <b>two</b></p><ul><li>x</li></ul><code>inline <div>block inside inline</div></code></section><section id=b class=reveal style='position:relative'><span>abs<i style='position:absolute;top:1px'>!</i></span></section><p id=q>tail</p></div>";
    let css = "body{margin:0} .reveal{opacity:0;color:red} .reveal.on{opacity:1;color:blue;background:#eee} li::before{content:'-';color:green} #q.big{margin-top:40px}";
    let build = |_doc: &Document, css: &str| {
        let env = MediaEnv { width: 800.0, height: 600.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        (idx, env)
    };
    let mut doc = crate::html::parse(html);
    let (idx, env) = build(&doc, css);
    let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
    let s0 = cas.compute(&doc);
    let vp = || Viewport { width: 800.0, height: 600.0 };
    let r0 = layout(&doc, &s0, &MonoMeasure, &NoImages, vp());
    assert_eq!(texts(&r0).len(), 1, "only the tail paints while the sections are transparent");
    // paint-only change: reveal both sections
    doc.attr_log.clear();
    let a = doc.get_element_by_id("a");
    doc.set_attr(a, "class", "reveal on");
    let b = doc.get_element_by_id("b");
    doc.set_attr(b, "class", "reveal on");
    let log = core::mem::take(&mut doc.attr_log);
    let d = cas.attr_dirty(&mut doc, &log).expect("dirty");
    let s1 = cas.compute_partial(&doc, &s0, &d.dirty);
    let r1 = repaint_only(r0, &doc, &s1, &MonoMeasure, &NoImages, vp()).unwrap_or_else(|e| panic!("paint-only path refused: {}", e));
    let full = layout(&doc, &s1, &MonoMeasure, &NoImages, vp());
    assert_eq!(r1.rects, full.rects);
    assert_eq!(alloc::format!("{:?}", r1.list.items), alloc::format!("{:?}", full.list.items));
    assert_eq!(texts(&r1).len(), texts(&full).len());
    assert!(texts(&r1).len() > 4);
    // layout change (margin): refused
    doc.attr_log.clear();
    let q = doc.get_element_by_id("q");
    doc.set_attr(q, "class", "big");
    let log = core::mem::take(&mut doc.attr_log);
    let d = cas.attr_dirty(&mut doc, &log).expect("dirty");
    let s2 = cas.compute_partial(&doc, &s1, &d.dirty);
    assert!(repaint_only(r1, &doc, &s2, &MonoMeasure, &NoImages, vp()).is_err());
}

/// A hidden element that gets a box (`display: none` -> `block` by a class or a style) is a
/// layout change: `repaint_only` only compares the boxes there are, so the caller checks the
/// changed elements' `display` with `display_changed` (a menu shown that way stayed invisible
/// in Webly, 10-27).
#[test]
fn shown_element_is_no_paint_only_change() {
    let html = "<div id=w><p>text</p><div id=m class=menu>menu</div><div id=s style='display:none'>styled</div></div>";
    let css = "body{margin:0} .menu{display:none} .menu.open{display:block;color:red} #w.dim{opacity:0.5}";
    let env = MediaEnv { width: 800.0, height: 600.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
    idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
    let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
    let vp = || Viewport { width: 800.0, height: 600.0 };
    let mut doc = crate::html::parse(html);
    let s0 = cas.compute(&doc);
    let r0 = layout(&doc, &s0, &MonoMeasure, &NoImages, vp());
    let m = doc.get_element_by_id("m");
    let st = doc.get_element_by_id("s");
    assert!(r0.rect_of(m).is_none() && r0.rect_of(st).is_none(), "both hidden at first");
    // a class shows the menu, a style the other one
    for (n, name, value) in [(m, "class", "menu open"), (st, "style", "display:block")] {
        doc.attr_log.clear();
        doc.set_attr(n, name, value);
        let log = core::mem::take(&mut doc.attr_log);
        let d = cas.attr_dirty(&mut doc, &log).expect("dirty");
        let s1 = cas.compute_partial(&doc, &s0, &d.dirty);
        assert_eq!(display_changed(&s0, &s1, &d.dirty), Some(n), "{} {}", name, value);
        let full = layout(&doc, &s1, &MonoMeasure, &NoImages, vp());
        assert!(full.rect_of(n).is_some(), "shown after a layout");
        doc.set_attr(n, name, if name == "class" { "menu" } else { "display:none" });
    }
    // a paint-only change stays one
    doc.attr_log.clear();
    let w = doc.get_element_by_id("w");
    doc.set_attr(w, "class", "dim");
    let log = core::mem::take(&mut doc.attr_log);
    let d = cas.attr_dirty(&mut doc, &log).expect("dirty");
    let s2 = cas.compute_partial(&doc, &s0, &d.dirty);
    assert_eq!(display_changed(&s0, &s2, &d.dirty), None);
}

#[test]
fn paint_only_diff_tolerates_nan() {
    let mut a = crate::css::style::ComputedStyle::initial();
    a.translate[0].0 = f32::NAN;
    let b = a.clone();
    assert!(a != b);
    assert!(super::paint_only_diff(&a, &b));
    let mut c = b.clone();
    c.width = crate::css::style::ComputedStyle::initial().width;
    c.font_size += 1.0;
    assert!(!super::paint_only_diff(&a, &c));
}

#[test]
fn grid_template_areas() {
    let css = "body{margin:0} #g{display:grid;grid-template-columns:100px 1fr;grid-template-areas:'head head' 'side main';column-gap:10px}
               #h{grid-area:head;height:20px} #s{grid-area:side;height:30px} #m{grid-area:main;height:40px}";
    // source order differs from the area order
    let (d, r) = run("<div id=g><div id=m>m</div><div id=s>s</div><div id=h>h</div></div>", css, 500.0);
    assert_eq!(rect(&d, &r, "h"), (0.0, 0.0, 500.0, 20.0));
    assert_eq!(rect(&d, &r, "s"), (0.0, 20.0, 100.0, 30.0));
    let m = rect(&d, &r, "m");
    assert_eq!((m.0, m.1, m.2), (110.0, 20.0, 390.0));
}

#[test]
fn grid_minmax_length_shrinks() {
    // minmax(0, 600px) + a fixed 200px column in 500px: the first column gets what is left
    let css = "body{margin:0} #g{display:grid;grid-template-columns:minmax(0,600px) 200px}";
    let (d, r) = run("<div id=g><div id=a>a</div><div id=b>b</div></div>", css, 500.0);
    assert_eq!(rect(&d, &r, "a").2, 300.0);
    assert_eq!(rect(&d, &r, "b").0, 300.0);
}

#[test]
fn multicol_list() {
    let css = "body{margin:0} ul{margin:0;padding:0;list-style:none;column-count:3;column-gap:0} li{height:10px}";
    let (d, r) = run("<ul id=u><li id=a>a</li><li>b</li><li id=c>c</li><li id=d>d</li><li>e</li><li id=f>f</li></ul>", css, 300.0);
    assert_eq!(rect(&d, &r, "a"), (0.0, 0.0, 100.0, 10.0));
    assert_eq!(rect(&d, &r, "c").0, 100.0);
    assert_eq!(rect(&d, &r, "c").1, 0.0);
    assert_eq!(rect(&d, &r, "f").0, 200.0);
    assert_eq!(rect(&d, &r, "u").3, 20.0);
}

#[test]
fn table_moves_below_float_when_too_wide() {
    let css = "body{margin:0} #f{float:right;width:200px;height:50px} table{width:250px;border-spacing:0}";
    let (d, r) = run("<div id=f></div><table id=t><tr><td>x</td></tr></table>", css, 400.0);
    assert!(rect(&d, &r, "t").1 >= 50.0);
}

#[test]
fn absolute_shrinks_to_its_text() {
    // MonoMeasure: 8px per char at 16px
    let (d, r) = run(
        "<div style='position:relative;width:170px;height:40px'><div id=a style='position:absolute;top:8px;left:8px'>alone</div><div id=b style='position:absolute;top:8px;right:0;padding:2px 8px'>9+</div></div>",
        "body{margin:20px}",
        400.0,
    );
    let a = rect(&d, &r, "a");
    assert_eq!((a.2, a.3), (40.0, 16.0 * 1.2), "auto-width absolute box = its text");
    let b = rect(&d, &r, "b");
    assert_eq!(b.2, 16.0 + 16.0);
    assert_eq!(b.0 + b.2, 20.0 + 170.0, "right: 0");
    assert!(texts(&r).iter().any(|t| t.2 == "alone") && texts(&r).iter().any(|t| t.2 == "9+"));
}

#[test]
fn nbsp_between_inline_elements_keeps_its_width() {
    // MonoMeasure: 8px per char at 16px
    let (_, r) = run("<p><i>ab</i>&nbsp;<b>cd</b> <u>e</u>&nbsp;&nbsp;f</p>", "body{margin:0}", 400.0);
    let t = texts(&r);
    let x_of = |s: &str| t.iter().find(|i| i.2.trim_matches('\u{a0}') == s || i.2 == s).map(|i| i.0).unwrap_or(-1);
    assert_eq!(x_of("ab"), 0);
    assert_eq!(x_of("cd"), 24, "one no-break space after 'ab'");
    // the same as flex items: the lone no-break space is an item with its own width
    let (_, r) = run("<div style='display:flex'><i>ab</i>&nbsp;<b>cd</b></div>", "body{margin:0}", 400.0);
    let t = texts(&r);
    assert_eq!(t.iter().find(|i| i.2 == "cd").map(|i| i.0), Some(24), "no-break space between flex items");
}

/// Clip depth (open PushClip count) at the text item `needle`.
fn clip_depth_at(r: &LayoutResult, needle: &str) -> i32 {
    let mut depth = 0;
    for it in &r.list.items {
        match it {
            Item::PushClip { .. } => depth += 1,
            Item::PopClip => depth -= 1,
            Item::Text { text, .. } if &**text == needle => return depth,
            _ => {}
        }
    }
    -1
}

#[test]
fn overflow_clips_positioned_descendants() {
    // a `position: relative` card in an `overflow: hidden` list is painted later (positioned
    // boxes are deferred) but must still be cut by the list (react.dev's video list)
    let (_, r) = run(
        "<div style='overflow:hidden;height:40px'><div style='position:relative'>rel</div><div>flow</div><div style='position:relative;z-index:2'>zed</div><div style='position:absolute;top:0'>abs</div></div>\
         <div style='position:relative;overflow:hidden;height:40px'><div style='position:absolute;top:0'>inside</div><div style='position:fixed;top:0'>fix</div></div>",
        "body{margin:0}",
        400.0,
    );
    assert_eq!(clip_depth_at(&r, "flow"), 1);
    assert_eq!(clip_depth_at(&r, "rel"), 1, "relative child is clipped");
    assert_eq!(clip_depth_at(&r, "zed"), 1, "z-indexed child is clipped");
    // the clipping box is not positioned: an absolute box inside it escapes
    assert_eq!(clip_depth_at(&r, "abs"), 0);
    // here the clipping box is the containing block
    assert_eq!(clip_depth_at(&r, "inside"), 1);
    assert!(r.list.fixed.iter().all(|i| !matches!(i, Item::PushClip { .. })), "fixed content is not clipped");
    // every push has its pop
    let (mut d, mut min) = (0, 0);
    for it in &r.list.items {
        match it {
            Item::PushClip { .. } => d += 1,
            Item::PopClip => d -= 1,
            _ => {}
        }
        min = min.min(d);
    }
    assert_eq!((d, min), (0, 0));
}

#[test]
fn percent_height_in_fixed_parent() {
    let (d, r) = run(
        "<div style='height:150px;width:200px'><div id=a style='height:100%;overflow-y:scroll;padding:8px;box-sizing:border-box'><div style='height:400px'>tall</div></div></div>\
         <div style='height:150px;width:200px'><div id=b style='height:50%'><div style='height:400px'>tall</div></div></div>",
        "body{margin:0}",
        400.0,
    );
    assert_eq!(rect(&d, &r, "a").3, 150.0, "height: 100% of a fixed-height parent");
    assert_eq!(rect(&d, &r, "b").3, 75.0);
}

#[test]
fn percent_height_in_flex_item_with_fixed_height() {
    let (d, r) = run(
        "<div style='display:flex;align-items:flex-start'><div id=p style='height:150px;width:200px'><div id=a style='height:100%;overflow-y:scroll'><div style='height:400px'>tall</div></div></div></div>\
         <div style='display:flex;height:120px'><div id=q style='width:200px'><div id=b style='height:100%'><div style='height:400px'>tall</div></div></div></div>\
         <div style='display:flex;flex-direction:column;height:200px'><div style='height:40px'>head</div><div id=c style='flex:1;min-height:0;overflow:auto'><div style='height:400px'>tall</div></div></div>",
        "body{margin:0}",
        400.0,
    );
    assert_eq!(rect(&d, &r, "p").3, 150.0);
    assert_eq!(rect(&d, &r, "a").3, 150.0, "height: 100% inside a flex item with its own height");
    assert_eq!(rect(&d, &r, "q").3, 120.0, "stretched flex item");
    assert_eq!(rect(&d, &r, "b").3, 120.0, "height: 100% inside a stretched flex item");
    assert_eq!(rect(&d, &r, "c").3, 160.0, "flex: 1 list in a fixed-height column");
}

#[test]
fn percent_height_page_case() {
    let (d, r) = run(
        "<div style='display:flex;flex-wrap:wrap;gap:14px;align-items:flex-start'><div style='width:220px;height:150px'>x</div><div id=p style='width:220px;height:150px;background:#dde3ee;border-radius:14px'><div id=a style='height:100%;overflow-y:scroll;padding:8px;box-sizing:border-box'><div style='font-size:11px'>C</div><div style='height:400px'>tall</div></div></div></div>",
        "body{margin:0}",
        1280.0,
    );
    assert_eq!(rect(&d, &r, "p").3, 150.0);
    assert_eq!(rect(&d, &r, "a").3, 150.0);
}

#[test]
fn overflow_one_axis_and_body() {
    // `overflow-y` alone makes a clipping box too (the other axis computes to auto)
    let (_, r) = run("<div style='overflow-y:scroll;height:40px'><div style='position:relative'>rel</div><div>flow</div></div>", "body{margin:0}", 400.0);
    assert_eq!(clip_depth_at(&r, "flow"), 1);
    assert_eq!(clip_depth_at(&r, "rel"), 1);
    // body overflow belongs to the window: a full-height body does not cut the page
    let (_, r) = run("<div style='height:1500px'>tall</div><p>end</p>", "html,body{height:100%;margin:0}body{overflow-x:hidden}", 400.0);
    assert_eq!(clip_depth_at(&r, "end"), 0);
    assert!(r.height > 1500.0, "page height {}", r.height);
}

/// Scrolls element `id` and rebuilds the display list (what the page does on a wheel step).
fn scroll_to(d: &mut Document, st: &crate::css::style::Styles, r: LayoutResult, id: &str, x: f32, y: f32) -> LayoutResult {
    let n = d.get_element_by_id(id);
    d.set_scroll(n, x, y);
    relist(r, d, st, &MonoMeasure, &NoImages, Viewport { width: 400.0, height: 600.0 })
}

fn thumbs(r: &LayoutResult) -> Vec<(i32, i32, i32, i32)> {
    r.list.items.iter().filter_map(|i| match i {
        Item::Rect { x, y, w, h, radius: 2, color } if color.a == 150 => Some((*x, *y, *w, *h)),
        _ => None,
    }).collect()
}

#[test]
fn inner_scroll_moves_content() {
    let html = "<div id=list style='overflow-y:auto;height:100px;width:200px'><div id=a style='height:60px'>one</div><div id=b style='height:60px;position:relative'>two</div><div id=c style='height:60px'>three</div></div><div id=after style='height:40px'>after</div>";
    let (mut d, st, r) = run_styles(html, "body{margin:0}", 400.0);
    let list = d.get_element_by_id("list");
    assert_eq!(r.scroll_metrics(&d, list), Some((200.0, 100.0, 200.0, 180.0)));
    let sc = *r.scroller(list).expect("the list scrolls");
    assert_eq!((sc.x, sc.y, sc.w, sc.h), (0.0, 0.0, 200.0, 100.0));
    assert_eq!((sc.pos, sc.max, sc.user.1, sc.fixed), ((0.0, 0.0), (0.0, 80.0), true, false));
    assert_eq!(rect(&d, &r, "b").1, 60.0);
    let t0 = thumbs(&r);
    assert_eq!(t0.len(), 1, "one vertical thumb: {:?}", t0);
    assert_eq!((t0[0].0, t0[0].1, t0[0].2), (193, 2, 5));

    let r = scroll_to(&mut d, &st, r, "list", 0.0, 50.0);
    assert_eq!(rect(&d, &r, "list").1, 0.0, "the box itself stays");
    assert_eq!(rect(&d, &r, "a").1, -50.0);
    assert_eq!(rect(&d, &r, "b").1, 10.0, "a relative (deferred) child scrolls too");
    assert_eq!(rect(&d, &r, "c").1, 70.0);
    assert_eq!(rect(&d, &r, "after").1, 100.0, "what follows the box does not move");
    let ys: Vec<(i32, String)> = texts(&r).into_iter().map(|t| (t.1, t.2)).collect();
    assert!(ys.iter().any(|(y, t)| t == "two" && *y >= 10 && *y < 30), "{:?}", ys);
    assert_eq!(r.scroller(list).unwrap().pos, (0.0, 50.0));
    let t1 = thumbs(&r);
    assert!(t1[0].1 > t0[0].1 && t1[0].3 == t0[0].3, "thumb moved down: {:?} -> {:?}", t0, t1);
    // hit testing follows the scroll and stops at the cut
    let (a, c, after) = (d.get_element_by_id("a"), d.get_element_by_id("c"), d.get_element_by_id("after"));
    assert_eq!(r.hit(10.0, 5.0, &d), a);
    assert_eq!(r.hit(10.0, 90.0, &d), c);
    assert_eq!(r.hit(10.0, 110.0, &d), after, "c reaches y 130 but is cut at 100");

    // past the end: clamped
    let r = scroll_to(&mut d, &st, r, "list", 0.0, 500.0);
    assert_eq!(r.scroller(list).unwrap().pos, (0.0, 80.0));
    assert_eq!(rect(&d, &r, "c").1, 40.0);
    // back to the top: the same list as the first one
    let r2 = scroll_to(&mut d, &st, r, "list", 0.0, 0.0);
    assert_eq!(thumbs(&r2), t0);
    assert!(d.scroll.is_empty());
}

#[test]
fn inner_scroll_absolute_and_nested() {
    // an absolute box whose containing block is outside the scrolling box stays put; one
    // whose containing block is the scrolling box moves with it
    let html = "<div id=s style='overflow:auto;height:50px'><div style='height:200px'>x</div><div id=out style='position:absolute;top:10px;left:0'>out</div></div>\
                <div id=t style='overflow:auto;height:50px;position:relative'><div style='height:200px'>x</div><div id=in style='position:absolute;top:10px;left:0'>in</div></div>";
    let (mut d, st, r) = run_styles(html, "body{margin:0}", 400.0);
    let (o0, i0) = (rect(&d, &r, "out").1, rect(&d, &r, "in").1);
    let r = scroll_to(&mut d, &st, r, "s", 0.0, 30.0);
    let r = scroll_to(&mut d, &st, r, "t", 0.0, 30.0);
    assert_eq!(rect(&d, &r, "out").1, o0);
    assert_eq!(rect(&d, &r, "in").1, i0 - 30.0);

    // nested: the inner box moves with the outer one, and keeps its own position
    let html = "<div id=o style='overflow:auto;height:100px'><div style='height:30px'>top</div><div id=i style='overflow:auto;height:40px'><div id=k style='height:90px'>inner</div></div><div style='height:200px'>rest</div></div>";
    let (mut d, st, r) = run_styles(html, "body{margin:0}", 400.0);
    let r = scroll_to(&mut d, &st, r, "i", 0.0, 25.0);
    let r = scroll_to(&mut d, &st, r, "o", 0.0, 20.0);
    let (o, i) = (d.get_element_by_id("o"), d.get_element_by_id("i"));
    assert_eq!(r.scroller(i).map(|s| (s.y, s.pos.1, s.max.1)), Some((10.0, 25.0, 50.0)));
    assert_eq!(r.scroller(o).map(|s| (s.y, s.pos.1)), Some((0.0, 20.0)));
    assert_eq!(rect(&d, &r, "k").1, 30.0 - 20.0 - 25.0);
    // `overflow: hidden` scrolls from scripts only: no thumb, not user-scrollable
    let (mut d, st, r) = run_styles("<div id=h style='overflow:hidden;height:40px'><div id=k style='height:90px'>x</div></div>", "body{margin:0}", 400.0);
    assert!(r.list.scrollers.is_empty() && thumbs(&r).is_empty());
    let r = scroll_to(&mut d, &st, r, "h", 0.0, 20.0);
    assert_eq!(rect(&d, &r, "k").1, -20.0);
    assert_eq!(r.list.scrollers.len(), 1);
    assert_eq!(r.list.scrollers[0].user, (false, false));
    assert!(thumbs(&r).is_empty());
}

/// Rounds every measured string to a whole pixel (like the kernel's scaled bitmap font):
/// the width of a sentence is then not the sum of its words.
struct RoundMeasure;
impl TextMeasure for RoundMeasure {
    fn width(&self, s: &str, px: f32, _bold: bool) -> f32 {
        ((s.chars().count() as f32) * px * 0.53 + 0.5) as i32 as f32
    }
}

#[test]
fn shrink_to_fit_nowrap_label_keeps_its_text() {
    // Facebook's text wrapper: a block that cuts with an ellipsis, inside a box sized by its
    // content. Sizing measured the sentence in one go, the line word by word: one pixel
    // apart, and "Log in" became "Log..." (10-03)
    let css = "body{margin:0;font-size:15px} .t{display:block;max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap} .w{word-spacing:3px}";
    let html = "<div style='float:left'><span class=t>Forgot password?</span></div><div style='display:inline-flex'><span class=t>Create new account</span></div><div style='display:flex;justify-content:center;width:300px'><span class='t w'>Log in to a b c d e</span></div>";
    let doc = crate::html::parse(html);
    let env = MediaEnv { width: 600.0, height: 600.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
    idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
    let styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    let r = layout(&doc, &styles, &RoundMeasure, &NoImages, Viewport { width: 600.0, height: 600.0 });
    let all: String = texts(&r).into_iter().map(|t| t.2).collect::<Vec<_>>().join(" ");
    for w in ["Forgot", "password?", "Create", "new", "account", "Log", "in", "to", "e"] {
        assert!(all.split(' ').any(|x| x == w), "'{}' is missing: {}", w, all);
    }
    assert!(!all.contains("...") && !all.contains('\u{2026}'), "cut: {}", all);
}

#[test]
fn unsupported_media_says_so() {
    // a video to watch gets the card with both lines, an embedded player is named a video
    let html = "<video id=v controls width=420 height=236></video><iframe id=y width=400 height=220 src='https://www.youtube.com/embed/x'></iframe><iframe id=m width=400 height=220 src='https://www.google.com/maps/embed?pb=1'></iframe>";
    let (d, r) = run(html, "body{margin:0}", 900.0);
    let all: Vec<String> = texts(&r).into_iter().map(|t| t.2).collect();
    assert_eq!(all.iter().filter(|t| t.as_str() == "Video is not supported yet").count(), 2, "{:?}", all);
    assert_eq!(all.iter().filter(|t| t.as_str() == "Maps are not supported yet").count(), 1, "{:?}", all);
    assert_eq!(all.iter().filter(|t| t.as_str() == "Coming soon").count(), 3, "{:?}", all);
    assert_eq!(rect(&d, &r, "y").2, 400.0);
    // decoration says nothing: a silent autoplay video, a canvas behind the page, an empty frame
    let quiet = "<div style='position:relative;height:200px'><video autoplay muted loop style='position:absolute;inset:0;width:100%;height:100%'></video><canvas style='position:absolute;inset:0' width=300 height=200></canvas></div><video autoplay muted width=300 height=170></video><iframe width=300 height=200></iframe><audio src=a.mp3></audio>";
    let (_, r) = run(quiet, "body{margin:0}", 900.0);
    assert!(texts(&r).is_empty(), "{:?}", texts(&r));
    // too small for words: no text either
    let (_, r) = run("<video controls width=90 height=60></video>", "body{margin:0}", 900.0);
    assert!(texts(&r).is_empty(), "{:?}", texts(&r));
    // a player with controls is a bar
    let (d, r) = run("<audio id=a controls></audio>", "body{margin:0}", 900.0);
    assert_eq!((rect(&d, &r, "a").2, rect(&d, &r, "a").3), (300.0, 54.0));
    assert!(texts(&r).iter().any(|t| t.2 == "Audio is not supported yet"), "{:?}", texts(&r));
}

#[test]
fn hit_reaches_into_a_frame() {
    // a deep page around a shallow frame document: the frame's content must still win the hit
    // (depth counted through the frame, `frames::depth_in_page`)
    let mut doc = crate::html::parse("<div><div><div><div><div><div><iframe id=f src='https://b.org/x.html' width=300 height=200 style='border:0;display:block'></iframe></div></div></div></div></div></div>");
    let page = "https://a.org/";
    let f = doc.get_element_by_id("f");
    crate::frames::take_loads(&mut doc, page, page);
    let root = crate::frames::set_src_content(&mut doc, f, "https://b.org/x.html", "<body style='margin:0'><p id=p style='margin:0;height:40px'>in the frame</p></body>");
    let env = MediaEnv { width: 800.0, height: 600.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
    idx.add_sheet(&parse_stylesheet("body{margin:0}"), Origin::Author, &env);
    let mut styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    crate::frames::cascade_frames(&doc, &mut styles, &env);
    let r = layout(&doc, &styles, &MonoMeasure, &NoImages, Viewport { width: 800.0, height: 600.0 });
    let p = doc.descendants(root).find(|&n| doc.attr(n, "id") == Some("p")).unwrap();
    let (fx, fy, _, _) = r.rect_of(f).unwrap();
    // on the frame's paragraph: the paragraph; under it, inside the frame: the iframe, which a
    // pointer turns into the frame's root element
    assert_eq!(r.hit(fx + 5.0, fy + 5.0, &doc), p);
    let below = r.hit(fx + 5.0, fy + 150.0, &doc);
    let target = crate::frames::pointer_target(&doc, below);
    assert!(below == f || doc.top_of(below) == root, "{}", doc.tag(below));
    assert_eq!(doc.top_of(target), root);
    // the page's elementFromPoint answers with the iframe, the frame's with its own node
    assert_eq!(crate::frames::in_doc(&doc, p, doc.root), f);
    assert_eq!(crate::frames::in_doc(&doc, p, root), p);
    assert_eq!(crate::frames::in_doc(&doc, f, root), NONE);
    assert_eq!(crate::frames::parent_in_page(&doc, root), f);
}

#[test]
fn pinned_box_over_the_page_text_it_covers() {
    // a big fixed box with page content after it is pinned (painted inside the page's list):
    // the text under it was painted before it (the box is on top: a captcha's challenge
    // bubble), a positioned box after it was painted later (a dialog over a frozen page)
    let (d, r) = run(
        "<p id=t>under</p><div id=f style='position:fixed;top:0;left:0;width:800px;height:600px'><button id=b style='position:absolute;top:10px;left:10px'>pick</button></div><div id=after style='position:relative'>later</div>",
        "body{margin:0;height:1000px}",
        800.0,
    );
    assert!(r.list.pins > 0, "the fixed box is pinned");
    let pi = r.list.pinned_rects.iter().position(|(n, ..)| *n == d.get_element_by_id("b")).expect("button in pinned_rects");
    let ti = r.rects.iter().position(|(n, ..)| *n == d.get_element_by_id("t")).expect("p in rects");
    let ai = r.rects.iter().position(|(n, ..)| *n == d.get_element_by_id("after")).expect("after in rects");
    assert!(r.pinned_over(pi, ti), "the pinned button is painted after the text under it");
    assert!(!r.pinned_over(pi, ai), "the positioned box after it is painted later");
}

/// L1.1: the rect index answers exactly what the scans of `rect_of` / `scroll_metrics` do,
/// for every node: inline elements over several lines (several rects), fixed boxes (their
/// rects in the display list), scrolling boxes, hidden ones, text nodes.
#[test]
fn rect_index_answers_like_the_scans() {
    let html = "<div id=a style='width:120px'>some <span id=s>words that wrap over <b id=bb>more than</b> one line</span> here</div>\
        <div id=f style='position:fixed;top:5px;left:7px;width:40px;height:30px'><i id=fi>fixed</i></div>\
        <div id=o style='overflow:auto;height:40px;width:90px'><p id=op>a</p><p>b</p><p>c</p><p>d</p><p>e</p></div>\
        <div id=n style='display:none'><p id=np>gone</p></div>\
        <table><tr><td id=td1>x</td><td>y</td></tr></table><ul><li id=li1>one</li><li>two</li></ul>";
    let (d, r) = run(html, "body{margin:3px} p{margin:2px 0}", 400.0);
    let ix = RectIndex::new(&r);
    assert_eq!(ix.of, RectIndex::key(&r));
    let mut found = 0;
    for n in 0..d.nodes.len() as NodeId + 3 {
        let a = r.rect_of(n);
        let b = ix.rect_of(&r, n);
        assert_eq!(a.map(|v| (v.0.to_bits(), v.1.to_bits(), v.2.to_bits(), v.3.to_bits())), b.map(|v| (v.0.to_bits(), v.1.to_bits(), v.2.to_bits(), v.3.to_bits())), "rect of node {}", n);
        if (n as usize) < d.nodes.len() {
            let a = r.scroll_metrics(&d, n);
            let b = ix.scroll_metrics(&r, &d, n);
            assert_eq!(a, b, "scroll metrics of node {}", n);
        }
        found += a.is_some() as usize;
    }
    assert!(found > 10, "too few rects: {}", found);
    // several rects (the span over lines), a fixed one, a scroller
    assert!(r.rects.iter().filter(|x| x.0 == d.get_element_by_id("s")).count() > 1);
    assert!(ix.rect_of(&r, d.get_element_by_id("f")).is_some());
    let o = ix.scroll_metrics(&r, &d, d.get_element_by_id("o")).unwrap();
    assert!(o.3 > o.1, "the box scrolls: {:?}", o);
    assert!(ix.rect_of(&r, d.get_element_by_id("np")).is_none());
}

/// 7.3 px a character at 16 px: words never end on a whole pixel (the device's font in fractions).
pub(crate) struct FracMeasure;
impl TextMeasure for FracMeasure {
    fn width(&self, s: &str, px: f32, _bold: bool) -> f32 {
        s.chars().count() as f32 * px * 7.3 / 16.0
    }
}

fn run_with(html: &str, css: &str, width: f32, m: &dyn TextMeasure) -> (Document, LayoutResult) {
    let doc = crate::html::parse(html);
    let env = MediaEnv { width, height: 600.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
    idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
    let styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    let r = layout(&doc, &styles, m, &NoImages, Viewport { width, height: 600.0 });
    (doc, r)
}

#[test]
fn runs_start_where_the_text_before_them_ends() {
    // web-render B2: "caused by mantle plumes" with a link in the middle - each run is drawn from its exact pen
    // (x + sub / 64), no rounding gap before or after the link
    let (_, r) = run_with("<p>caused by <a href=#>mantle</a> plumes.</p>", "body{margin:0} p{margin:0}", 800.0, &FracMeasure);
    let runs: Vec<(f32, f32, String)> = r.list.items.iter().filter_map(|i| match i {
        Item::Text { x, w, text, fx, .. } => Some((*x as f32 + fx.sub as f32 / 64.0, *w as f32, String::from(&**text))),
        _ => None,
    }).collect();
    assert_eq!(runs.len(), 3, "{:?}", runs);
    let cw = 7.3;
    assert!((runs[1].0 - "caused by ".len() as f32 * cw).abs() < 1.0 / 64.0 + 0.001, "{:?}", runs);
    assert!((runs[2].0 - "caused by mantle ".len() as f32 * cw).abs() < 1.0 / 64.0 + 0.001, "{:?}", runs);
    assert_eq!(runs[2].2, "plumes.");
}

#[test]
fn word_cache_measures_a_word_once() {
    use core::cell::Cell;
    struct Counting(Cell<u32>);
    impl TextMeasure for Counting {
        fn width(&self, s: &str, px: f32, b: bool) -> f32 {
            self.0.set(self.0.get() + 1);
            FracMeasure.width(s, px, b)
        }
    }
    let m = Counting(Cell::new(0));
    let (_, r) = run_with("<div style='display:flex'><p>the cat and the dog and the bird</p></div>", "body{margin:0}", 800.0, &m);
    let n = m.0.get();
    let (_, r2) = run_with("<div style='display:flex'><p>the cat and the dog and the bird</p></div>", "body{margin:0}", 800.0, &FracMeasure);
    assert!(n <= 8, "{} measures for 6 different words + a space", n);
    assert_eq!(texts(&r), texts(&r2));
}

#[test]
fn flex_one_in_a_column_of_no_height_keeps_its_content() {
    // web-render B3: the chart - `flex: 1 1 0%` (Tailwind flex-1) in a flex column of no set height
    let html = "<figure id=f style='display:flex;flex-direction:column;margin:0;width:600px'>\
        <div id=row style='display:flex;align-items:center;flex:1 1 0%'><div style='width:20px;flex-shrink:0'>y</div>\
        <div style='min-width:0;flex:1 1 0%'><div id=ar style='aspect-ratio:4/3;width:100%'></div></div></div><p id=p style='margin:0'>x</p></figure>";
    let (d, r) = run(html, "body{margin:0}", 800.0);
    let row = rect(&d, &r, "row");
    let ar = rect(&d, &r, "ar");
    assert_eq!(row.3, 435.0, "{:?}", row);
    assert_eq!(ar.1, row.1, "the chart is inside its row: {:?} {:?}", ar, row);
    assert!(rect(&d, &r, "p").1 >= row.1 + row.3);
    // `flex: 1` alone (basis 0%) too, and a set height still wins over the content
    let (d, r) = run("<div style='display:flex;flex-direction:column'><div id=a style='flex:1'><div style='height:50px'></div></div></div>", "body{margin:0}", 800.0);
    assert_eq!(rect(&d, &r, "a").3, 50.0);
    let (d, r) = run("<div style='display:flex;flex-direction:column;height:100px'><div id=a style='flex:1 1 0%;min-height:0;overflow:hidden'><div style='height:500px'></div></div></div>", "body{margin:0}", 800.0);
    assert_eq!(rect(&d, &r, "a").3, 100.0);
}

#[test]
fn table_cell_of_width_1px_takes_its_content_up_to_its_max_width() {
    // web-render B4: time.mk's related lines - `width: 1px; max-width: 410px` nowrap ellipsis cell
    let html = "<div style='width:500px'><div id=t style='width:100%;display:table'>\
        <p id=c style='display:table-cell;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;width:1px;max-width:410px;margin:0'>a long title of a related article that does not fit at all in the line</p>\
        <a id=s style='white-space:nowrap;padding-left:6px'>Source</a></div></div>";
    let (d, r) = run(html, "body{margin:0}", 800.0);
    let c = rect(&d, &r, "c");
    assert_eq!(c.2, 410.0, "{:?}", c);
    assert_eq!(rect(&d, &r, "t").2, 500.0);
    let all: String = texts(&r).into_iter().map(|t| t.2).collect::<Vec<_>>().join(" ");
    assert!(all.contains("...") || all.contains('\u{2026}'), "cut with an ellipsis: {}", all);
}

#[test]
fn margins_of_empty_blocks_and_clearance() {
    // (V7 round, from time.mk and mk.wikipedia: Chrome's numbers)
    let css = ".g { display: grid } .f { display: flex; flex-direction: column } .e { margin: 24px 0 } .n { margin: 10px 0; height: 20px }
               .fl { float: left; width: 50px; height: 80px } .cl { clear: both } p { margin: 0; height: 10px }";
    let html = "<div class=g><div id=a1><div class=e></div></div></div>\
                <div class=g><div id=b1><div class=n></div></div></div>\
                <div class=f><div id=d1><div class=e></div></div></div>\
                <div class=g><div id=s1><div class=e><div></div></div></div></div>\
                <div id=c1><div class=fl></div><div class=fl></div><div class=cl></div></div>\
                <div id=h1><div class=e></div></div><p id=h2></p>";
    let (d, r) = run(html, css, 800.0);
    // a grid / flex item keeps the collapsed-through margin of an empty child inside
    assert_eq!(rect(&d, &r, "a1").3, 24.0);
    assert_eq!(rect(&d, &r, "b1").3, 40.0);
    assert_eq!(rect(&d, &r, "d1").3, 24.0);
    // an empty block holding only an empty block collapses through too (mk.wikipedia's site notice)
    assert_eq!(rect(&d, &r, "s1").3, 24.0);
    // an empty clearing block holds its parent open below the floats (time.mk's clusters)
    assert_eq!(rect(&d, &r, "c1").3, 80.0);
    // a normal block with only an empty child: the margins go through it
    let (h1, h2) = (rect(&d, &r, "h1"), rect(&d, &r, "h2"));
    assert_eq!(h1.3, 0.0);
    assert_eq!(h2.1, h1.1);
}

/// The texts of each line of box `id` (runs joined).
fn line_texts(d: &Document, r: &LayoutResult, id: &str) -> Vec<String> {
    let n = d.get_element_by_id(id);
    let b = r.boxes.iter().find(|b| b.node == n).expect("box");
    b.lines.iter().map(|l| l.runs.iter().map(|t| String::from(&*t.text)).collect::<Vec<_>>().join("|")).collect()
}

#[test]
fn text_layout_v7() {
    // every character 5 px wide (MonoMeasure at 10 px), lines 10 px
    let css = "div { font-size: 10px; line-height: 10px }
               .c { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden; width: 100px }
               .n { width: 60px } .w { width: 100px } .h { width: 40px } .bal { text-wrap: balance } .pre { text-wrap: pretty } .none { hyphens: none }";
    let html = "<div id=c class=c>one two three four five six seven eight nine ten eleven twelve</div>\
                <div id=s class=n>abcdefgh&shy;ijklmn</div>\
                <div id=sn class='n none'>abcdefgh&shy;ijklmn</div>\
                <div id=hy class=h>abcd twenty-one</div>\
                <div id=g class=w>aaa bbb ccc ddd eee fff ggg</div>\
                <div id=b class='w bal'>aaa bbb ccc ddd eee fff ggg</div>\
                <div id=p class='w pre'>aaa bbb ccc ddd eee fff ggg hh ii kkkkkkk</div>\
                <div id=q class=w>aaa bbb ccc ddd eee fff ggg hh ii kkkkkkk</div>";
    let (d, r) = run(html, css, 800.0);
    // line clamp: two lines high, the second ends with an ellipsis
    assert_eq!(rect(&d, &r, "c").3, 20.0);
    let c = line_texts(&d, &r, "c");
    assert!(c[1].ends_with('\u{2026}'), "{:?}", c);
    // a soft hyphen: the break shows a hyphen; `hyphens: none` keeps the word whole
    assert_eq!(line_texts(&d, &r, "s"), ["abcdefgh-", "ijklmn"]);
    assert_eq!(line_texts(&d, &r, "sn"), ["abcdefghijklmn"]);
    // a line may break after a hyphen inside a word
    assert_eq!(line_texts(&d, &r, "hy"), ["abcd", "twenty-", "one"]);
    // balance: the same two lines, the first one shorter than greedy
    assert_eq!(line_texts(&d, &r, "g"), ["aaa bbb ccc ddd eee", "fff ggg"]);
    assert_eq!(line_texts(&d, &r, "b"), ["aaa bbb ccc ddd", "eee fff ggg"]);
    // pretty: a last line of one word takes a word from the line before
    assert_eq!(line_texts(&d, &r, "q"), ["aaa bbb ccc ddd eee", "fff ggg hh ii", "kkkkkkk"]);
    let p = line_texts(&d, &r, "p");
    assert_eq!(p.len(), 3);
    assert!(p[2].contains(' '), "{:?}", p);
}

#[test]
fn list_text_styles() {
    use crate::css::style::ListStyle as L;
    assert_eq!(list_text(4, L::LowerGreek), "δ");
    assert_eq!(list_text(27, L::LowerAlpha), "aa");
    assert_eq!(list_text(49, L::UpperRoman), "XLIX");
    assert_eq!(list_text(1, L::DecimalLeadingZero), "01");
    assert_eq!(list_text(9, L::Armenian), "Թ");
    assert_eq!(list_text(18, L::Georgian), "იჱ");
    assert_eq!(list_text(10, L::CjkDecimal), "一〇");
    assert_eq!(list_text(0, L::LowerRoman), "0");
}

#[test]
fn counters_and_quotes() {
    let css = ".s { counter-reset: sec } h3 { counter-increment: sec; counter-reset: sub } h3::before { content: counter(sec, upper-roman) \". \" }
               h4 { counter-increment: sub } h4::before { content: counter(sec) \".\" counter(sub, lower-alpha) \" \" }
               ol { counter-reset: item; list-style: none } li { counter-increment: item } li::before { content: counters(item, \".\") \" \" }
               .fr { quotes: \"<<\" \">>\" \"<\" \">\" }";
    let html = "<div class=s><h3>A</h3><h4>x</h4><h4>y</h4><h3>B</h3><h4>z</h4></div>\
                <ol><li>p<ol><li>q</li><li>r<ol><li>s</li></ol></li></ol></li><li>t</li></ol>\
                <p><q>a <q>b</q></q> <span class=fr><q>c <q>d</q></q></span></p>";
    let (_, r) = run(html, css, 800.0);
    let all: Vec<String> = texts(&r).into_iter().map(|t| t.2).collect();
    let joined = all.join(" ");
    for want in ["I. A", "1.a x", "1.b y", "II. B", "2.a z", "1 p", "1.1 q", "1.2 r", "1.2.1 s", "2 t", "\u{201c}a \u{2018}b\u{2019}\u{201d}", "<<c <d>>>"] {
        let w: String = want.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(joined.contains(&w) || joined.replace(' ', "").contains(&w.replace(' ', "")), "missing {:?} in {:?}", want, joined);
    }
}

#[test]
fn picture_sources_and_srcset() {
    use crate::css::MediaEnv;
    use crate::layout::build::{choose_candidate, parse_srcset, source_size};
    let env = MediaEnv { width: 1280.0, height: 800.0, dark: false };
    // commas inside an address belong to it; a trailing comma ends it
    let c = parse_srcset("https://x/w_300,h_200/a.jpg 300w, b.jpg 600w,c.jpg, d.jpg 2x , e.jpg 1q");
    let urls: Vec<&str> = c.iter().map(|k| k.url).collect();
    assert_eq!(urls, ["https://x/w_300,h_200/a.jpg", "b.jpg", "c.jpg", "d.jpg"]);
    // density: 1x wins over 2x; src stands in as 1x
    assert_eq!(choose_candidate(&parse_srcset("a.jpg 2x"), Some("s.jpg"), None, &env).as_deref(), Some("s.jpg"));
    assert_eq!(choose_candidate(&parse_srcset("a.jpg 1x, b.jpg 2x"), Some("s.jpg"), None, &env).as_deref(), Some("a.jpg"));
    assert_eq!(choose_candidate(&parse_srcset("a.jpg 0.5x"), None, None, &env).as_deref(), Some("a.jpg"));
    // widths against sizes: the smallest that covers the slot
    let ss = parse_srcset("s.jpg 320w, m.jpg 640w, l.jpg 1280w, xl.jpg 2560w");
    assert_eq!(choose_candidate(&ss, None, Some("(max-width: 600px) 100vw, 600px"), &env).as_deref(), Some("m.jpg"));
    assert_eq!(choose_candidate(&ss, None, None, &env).as_deref(), Some("l.jpg"));
    assert_eq!(choose_candidate(&ss, None, Some("calc(50vw - 20px)"), &env).as_deref(), Some("m.jpg"));
    assert!((source_size("(min-width: 2000px) 10px, 33vw", &env).unwrap() - 422.4).abs() < 0.01);
    // <picture>: the first source whose media and type fit
    let html = r#"<picture>
        <source srcset="small.jpg" media="(max-width:734px)">
        <source srcset="tall.avif" type="image/avif" media="(min-height:776px)">
        <source srcset="tall.jpg, tall2x.jpg 2x" media="(min-width:0px) and (min-height:776px)">
        <source srcset="large.jpg" media="(max-height:775px)">
        <img id="i" src="fallback.jpg">
    </picture>"#;
    let doc = crate::html::parse(html);
    let el = doc.get_element_by_id("i");
    assert_eq!(crate::layout::build::image_src(&doc, el, &env).as_deref(), Some("tall.jpg"));
    let short = MediaEnv { width: 1280.0, height: 700.0, dark: false };
    assert_eq!(crate::layout::build::image_src(&doc, el, &short).as_deref(), Some("large.jpg"));
    let narrow = MediaEnv { width: 600.0, height: 900.0, dark: false };
    assert_eq!(crate::layout::build::image_src(&doc, el, &narrow).as_deref(), Some("small.jpg"));
}

#[test]
fn picture_lazy_stand_in_is_passed_over() {
    use crate::css::MediaEnv;
    let env = MediaEnv { width: 1280.0, height: 800.0, dark: false };
    let html = r#"<picture><source data-empty srcset="data:image/gif;base64,R0lGODlhAQABAHAAACH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==" media="(min-width:0px)"><img id="i" src="real.jpg"></picture>
        <picture><source srcset="data:image/gif;base64,R0lGODlhAQABAAAAACw=" data-srcset="lazy.jpg"><img id="j" src="data:image/gif;base64,R0lGODlhAQABAAAAACw="></picture>"#;
    let doc = crate::html::parse(html);
    assert_eq!(crate::layout::build::image_src(&doc, doc.get_element_by_id("i"), &env).as_deref(), Some("real.jpg"));
    assert_eq!(crate::layout::build::image_src(&doc, doc.get_element_by_id("j"), &env).as_deref(), Some("lazy.jpg"));
}

/// V8: Chrome's sizes for controls without CSS sizes, the built-in look's switches (`appearance`, a page's border /
/// background), `::placeholder`, `accent-color`, `<ol type>`, a closed `<details>`.
#[test]
fn form_controls_v8() {
    use crate::css::style::ListStyle;
    let html = "<input id=t><input id=s size=10><textarea id=a></textarea><select id=sel><option>abcd</option><option>ab</option></select>\
                <input type=checkbox id=c><input type=radio id=r><input type=file id=f><progress id=p></progress><meter id=m></meter>\
                <ol type=A id=o><li id=oi>x</li></ol><details id=d><summary>s</summary>hidden <b id=hb>text</b></details>\
                <input id=styled style='border:1px solid red'><button id=b>Go</button><input id=ph class=ph placeholder=x><input id=none style='appearance:none'>";
    let css = ".ph::placeholder{color:#d02060} body{margin:0;accent-color:#ff0000}";
    let (d, st, r) = run_styles(html, css, 1000.0);
    // a text field: 20 average characters + the bounding box less one average (Arial at 13.33 px: 177 px), its
    // 2 px border and 1px 2px padding
    assert_eq!(rect(&d, &r, "t").2, 185.0);
    // 10 characters: 10 x 8 + 25 - 8
    assert_eq!(rect(&d, &r, "s").2, 105.0);
    // a text area: 20 averages + the scroll bar, 1 px border, 2 px padding
    assert_eq!(rect(&d, &r, "a").2, 181.0);
    // a select: the widest option (whole pixels) + 20 for the arrow + its border
    assert_eq!(rect(&d, &r, "sel").2, 49.0);
    let c = rect(&d, &r, "c");
    assert_eq!((c.2, c.3), (13.0, 13.0));
    assert!(rect(&d, &r, "f").2 > 225.0);
    assert_eq!(rect(&d, &r, "p").2, 160.0);
    assert_eq!(rect(&d, &r, "m").2, 80.0);
    let sty = |id: &str| st.get(d.get_element_by_id(id)).unwrap().clone();
    assert_eq!(sty("oi").list_style, ListStyle::UpperAlpha);
    // a closed <details> shows only its summary
    assert!(r.rect_of(d.get_element_by_id("hb")).is_none());
    assert!(!r.list.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text.contains("hidden"))));
    // the page's border drops the built-in look; the UA's does not
    assert!(sty("styled").author_box);
    assert!(!sty("t").author_box);
    assert_eq!(sty("ph").placeholder_color, Some(crate::css::values::Color::rgb(0xd0, 0x20, 0x60)));
    assert_eq!(sty("c").accent, Some(crate::css::values::Color::rgb(255, 0, 0)));
    let frame = |id: &str| {
        let n = d.get_element_by_id(id);
        r.boxes.iter().find(|b| b.node == n).and_then(|b| crate::layout::paint::native_frame_of(&d, b))
    };
    assert!(frame("t").is_some());
    assert!(frame("b").is_some());
    assert!(frame("styled").is_none());
    assert!(frame("none").is_none());
}

/// V10: `@container` rules and `cq*` units against the containers of the last layout (a second pass applies them).
#[test]
fn container_queries() {
    let html = "<div class=wrap><div class='c n' id=narrow><div class=m id=mn>a</div></div><div class='c w' id=wide><div class=m id=mw>b</div><span class=u id=u>u</span></div></div>\
                <div class=h id=hero><p id=hp>x</p></div><div class=row><div class=f id=f1><i id=i1></i></div><div class=f id=f2><i id=i2></i></div></div>";
    let css = "body{margin:0} .c{container-type:inline-size;container-name:card} .n{width:200px} .w{width:600px}\
               .m{display:block;height:10px} @container card (min-width: 300px) { .m{display:flex;height:20px} }\
               @container (width > 500px) { .u{display:block;width:50cqi;height:5px} }\
               .h{container:hero/size;width:400px;height:100px} .h p{margin:0;height:10cqh}\
               @container hero (orientation: landscape) { .h p{width:25cqw} }\
               .row{display:flex;width:300px} .f{container-type:inline-size} #f2{flex:1} .f i{display:block;height:2px;width:100%}";
    let env = MediaEnv { width: 1000.0, height: 600.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
    idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
    assert!(idx.has_container && idx.has_cq);
    let mut doc = crate::html::parse(html);
    let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
    let st = cas.compute(&doc);
    let r = layout(&doc, &st, &MonoMeasure, &NoImages, Viewport { width: 1000.0, height: 600.0 });
    // before the containers are known no @container rule holds
    assert_eq!(rect(&doc, &r, "mw").3, 10.0);
    assert!(crate::layout::set_containers(&mut doc, &r));
    assert_eq!(doc.containers.len(), 5);
    let st = cas.compute(&doc);
    let r = layout(&doc, &st, &MonoMeasure, &NoImages, Viewport { width: 1000.0, height: 600.0 });
    // the narrow card keeps its block, the wide one gets the rule
    assert_eq!(rect(&doc, &r, "mn").3, 10.0);
    assert_eq!(rect(&doc, &r, "mw").3, 20.0);
    // 50cqi of the 600 px card
    assert_eq!(rect(&doc, &r, "u").2, 300.0);
    // a size container: 10cqh of 100 px, 25cqw of 400 px under a landscape query
    let hp = rect(&doc, &r, "hp");
    assert_eq!((hp.2, hp.3), (100.0, 10.0));
    // flex items with inline-size containment: no content width of their own (the first gets 0, the second the rest)
    assert_eq!(rect(&doc, &r, "f1").2, 0.0);
    assert_eq!(rect(&doc, &r, "f2").2, 300.0);
    // stable: the next layout gives the same containers
    assert!(!crate::layout::set_containers(&mut doc, &r));
}

#[test]
fn fit_images_inside_fixed_boxes() {
    struct Pics;
    impl ImageInfo for Pics {
        fn natural_size(&self, _: &str) -> Option<(u32,u32)> { Some((80, 40)) }
    }
    for (fit, expected) in [
        ("contain", (0, 30, 120, 60, false)),
        ("scale-down", (20, 40, 80, 40, false)),
        ("cover", (0, 0, 120, 120, true)),
        ("fill", (0, 0, 120, 120, false)),
    ] {
        let css = alloc::format!("body{{margin:0}} img{{display:block;width:120px;height:120px;object-fit:{}}}", fit);
        let (doc, styles, _) = run_styles("<img id=i src='photo.jpg'>", &css, 360.0);
        let lr = layout(&doc, &styles, &MonoMeasure, &Pics, Viewport { width: 360.0, height: 600.0 });
        assert_eq!(rect(&doc, &lr, "i"), (0., 0., 120., 120.));
        assert_eq!(lr.list.items.iter().find_map(|item| match item {
            Item::Image { x, y, w, h, cover, .. } => Some((*x, *y, *w, *h, *cover)),
            _ => None,
        }), Some(expected), "{}", fit);
    }
}
