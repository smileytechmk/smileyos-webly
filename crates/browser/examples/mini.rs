use webly_browser::{bundled, History, Page, ABOUT, HOME};
fn main() {
    webly_software::install_system().expect("font");
    let mut history = History::default();
    history.commit(HOME.into(), None);
    let mut page = Page::new(HOME, bundled(HOME).unwrap(), 960, 640);
    assert_eq!(page.doc.title(), "Webly");
    page.run_trusted(|| 0.);
    let before = page.paint();
    let (x, y, w, h) = page.rect("change").unwrap();
    page.click(x + w / 2., y + h / 2.);
    assert_eq!(
        page.doc.text_content(page.doc.get_element_by_id("message")),
        "JavaScript is running"
    );
    let after = page.paint();
    assert_ne!(before.as_slice() == after.as_slice(), true);
    let (x, y, w, h) = page.rect("about").unwrap();
    let next = page.click(x + w / 2., y + h / 2.).unwrap();
    assert_eq!(next, ABOUT);
    history.commit(next, None);
    assert_eq!(history.relative(-1), Some(HOME));
    let other = Page::new(ABOUT, bundled(ABOUT).unwrap(), 960, 640);
    assert_eq!(other.doc.title(), "About Webly");
    history.commit(history.relative(-1).unwrap().into(), Some(-1));
    assert_eq!(history.current(), Some(HOME));
    let mut enc = png::Encoder::new(std::fs::File::create("mini.png").unwrap(), 960, 640);
    enc.set_color(png::ColorType::Rgb);
    let rgb: Vec<u8> = after
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    enc.write_header().unwrap().write_image_data(&rgb).unwrap();
    println!("DOM, click, paint, navigation and back passed. Saved mini.png");
}
