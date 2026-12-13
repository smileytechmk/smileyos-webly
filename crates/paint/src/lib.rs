//! Process-wide raster port. Install once at startup, before layout or painting.
//! Buffers use BGR(A), strides count pixels. Pen positions use 1/256 pixels.
//! Face methods take quarter-pixel sizes, fallback methods take whole pixels.
#![no_std]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Bold,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}
impl Color {
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}
pub struct Paint {
    pub has_glyph: fn(u32) -> bool,
    pub measure_text_prop_w: fn(&[u8], usize, Weight) -> usize,
    pub measure_text_prop_w256: fn(&[u8], usize, Weight) -> i64,
    pub measure_face_w256: fn(&[u8], usize, u32, Weight) -> i64,
    pub fit_prefix_px_w: fn(&[u8], usize, usize, Weight) -> usize,
    pub draw_face_pen:
        fn(&mut [u8], usize, usize, i64, usize, &[u8], &Color, usize, u32, Weight, i64) -> i64,
    pub draw_text_prop_pen_w:
        fn(&mut [u8], usize, usize, i64, usize, &[u8], &Color, usize, Weight, i64) -> i64,
    pub face_info: fn(u32) -> u8,
    pub face_metrics: fn(u32) -> Option<(i32, i32, i32)>,
    pub face_kern: fn(u32, u32, u32, usize) -> i64,
    pub face_widths: fn(u32) -> Option<(i32, i32)>,
    pub use_rounded_corners: fn() -> bool,
    pub fill_rect: fn(&mut [u8], usize, usize, usize, usize, usize, usize, &Color),
    pub fill_rounded_rect:
        Option<fn(&mut [u8], usize, usize, usize, usize, usize, usize, usize, &Color)>,
    pub draw_rounded_rect_thick:
        Option<fn(&mut [u8], usize, usize, usize, usize, usize, usize, usize, usize, &Color)>,
    pub blend_over: fn(&mut [u8], usize, usize, usize, usize, &Color, u32),
}
static HOST: spin::Once<&'static Paint> = spin::Once::new();
pub fn install(p: &'static Paint) {
    assert!(
        core::ptr::eq(*HOST.call_once(|| p), p),
        "a different paint port is already installed"
    );
}
#[inline]
pub fn host() -> &'static Paint {
    HOST.get()
        .expect("install the host paint port before layout")
}
