//! Prints the text items of a page (debug aid): cargo run --features render --example items -- page.html [width]
use smiley_web::css::{self, selectors::State, style::Cascade, MediaEnv, Origin, RuleIndex};
use smiley_web::layout::{self, paint::Item, TextMeasure, Viewport};

struct M;
impl TextMeasure for M {
    fn width(&self, s: &str, px: f32, bold: bool) -> f32 {
        let px = (px + 0.5) as usize;
        let wt = if bold { smiley_web::paint::Weight::Bold } else { smiley_web::paint::Weight::Regular };
        let norm = smiley_web::render::normalize_text(s);
        let s = norm.as_deref().unwrap_or(s);
        (smiley_web::paint::host().measure_text_prop_w)(s.as_bytes(), px.max(1), wt) as f32
    }
}

fn main() {
    webly_software::install_system().unwrap();
    let a: Vec<String> = std::env::args().collect();
    let html = std::fs::read(&a[1]).unwrap();
    let width: f32 = a.get(2).and_then(|w| w.parse().ok()).unwrap_or(1280.0);
    let doc = smiley_web::html::parse(&smiley_web::encoding::decode(&html, ""));
    let env = MediaEnv { width, height: 800.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&css::parse_stylesheet(css::ua::UA_CSS), Origin::Ua, &env);
    for l in doc.descendants(doc.root).collect::<Vec<_>>() {
        if doc.is_tag(l, "style") {
            idx.add_sheet(&css::parse_stylesheet(&doc.text_content(l)), Origin::Author, &env);
        }
    }
    let styles = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
    let lr = layout::layout(&doc, &styles, &M, &layout::NoImages, Viewport { width, height: 800.0 });
    for it in &lr.list.items {
        if let Item::Text { x, y, w, text, px, bold, italic, fx, .. } = it {
            println!("text x={} y={} w={} px={} b={} i={} sp={} {:?}", x, y, w, px, bold, italic, fx.spacing, text);
        }
    }
}
