//! Web fonts of pages: the `@font-face` rules of the style sheets and the families they
//! name. A family gets an id of its own (16 and up, below are the built-in faces) the first time a sheet names it;
//! the ids are the same for every page and live until the OS restarts (a family a page asks for by a name another
//! page loaded is drawn in those files). The host (Webly) loads the files when text asks for them.

use super::tokenizer::{self, Tok};
use super::Decl;
use alloc::string::String;
use alloc::sync::Arc as Rc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The first id of a web font family (`ComputedStyle::family`; 0..15 are built-in faces).
pub const FIRST_WEB_FAMILY: u16 = 16;
/// Families a session can name (ids up to 4095: 12 bits of a text face key).
pub const MAX_FAMILIES: usize = 4095 - FIRST_WEB_FAMILY as usize;

/// `font-display`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Auto,
    Block,
    Swap,
    Fallback,
    Optional,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Src {
    /// absolute address (resolved against the sheet's own)
    pub url: String,
    /// `format(...)` lowercased ("woff2", "woff", "truetype", "opentype", ...), "" when not given
    pub format: String,
}

/// One `@font-face`.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// the family name as a key: lowercased, quotes and outer spaces gone
    pub family: String,
    pub srcs: Vec<Src>,
    /// `font-weight` (a range for a variable font)
    pub weight: (u16, u16),
    pub italic: bool,
    /// `unicode-range` (inclusive); empty = every character
    pub ranges: Vec<(u32, u32)>,
    pub display: Display,
}

impl Face {
    /// Holds character `c` by its `unicode-range`.
    pub fn covers(&self, c: u32) -> bool {
        self.ranges.is_empty() || self.ranges.iter().any(|&(a, b)| c >= a && c <= b)
    }
    /// The first source in a format we read (woff2, woff, truetype, opentype; no format given = try it).
    pub fn best_src(&self) -> Option<&Src> {
        self.srcs.iter().find(|s| matches!(s.format.as_str(), "" | "woff2" | "woff" | "truetype" | "opentype" | "woff2-variations" | "woff-variations" | "truetype-variations" | "opentype-variations"))
    }
}

/// A family name as a key (lowercase, unquoted).
pub fn key(name: &str) -> String {
    name.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_ascii_lowercase()
}

fn text_of(t: &[Tok]) -> String {
    tokenizer::serialize(t)
}

/// The `@font-face` of these declarations (None without a family or a source).
pub fn parse_face(decls: &[Decl]) -> Option<Face> {
    let mut f = Face { family: String::new(), srcs: Vec::new(), weight: (400, 400), italic: false, ranges: Vec::new(), display: Display::Auto };
    for d in decls {
        match d.name.as_str() {
            "font-family" => {
                let mut name = String::new();
                for t in &d.value {
                    match t {
                        Tok::Str(s) => name.push_str(s),
                        Tok::Ident(s) => {
                            if !name.is_empty() && !name.ends_with(' ') {
                                name.push(' ');
                            }
                            name.push_str(s);
                        }
                        Tok::Ws => {
                            if !name.is_empty() && !name.ends_with(' ') {
                                name.push(' ');
                            }
                        }
                        _ => {}
                    }
                }
                f.family = key(&name);
            }
            "src" => f.srcs = parse_src(&d.value),
            "font-weight" => {
                let nums: Vec<u16> = d
                    .value
                    .iter()
                    .filter_map(|t| match t {
                        Tok::Number(v, _) => Some(v.clamp(1.0, 1000.0) as u16),
                        Tok::Ident(s) if s.eq_ignore_ascii_case("bold") => Some(700),
                        Tok::Ident(s) if s.eq_ignore_ascii_case("normal") => Some(400),
                        _ => None,
                    })
                    .collect();
                match nums.as_slice() {
                    [a] => f.weight = (*a, *a),
                    [a, b, ..] => f.weight = ((*a).min(*b), (*a).max(*b)),
                    _ => {}
                }
            }
            "font-style" => {
                let t = text_of(&d.value).to_ascii_lowercase();
                f.italic = t.contains("italic") || t.contains("oblique");
            }
            "unicode-range" => f.ranges = parse_ranges(&text_of(&d.value)),
            "font-display" => {
                f.display = match text_of(&d.value).trim().to_ascii_lowercase().as_str() {
                    "block" => Display::Block,
                    "swap" => Display::Swap,
                    "fallback" => Display::Fallback,
                    "optional" => Display::Optional,
                    _ => Display::Auto,
                }
            }
            _ => {}
        }
    }
    if f.family.is_empty() || f.srcs.is_empty() {
        return None;
    }
    Some(f)
}

/// `src: url(a) format("woff2"), url(b) format("woff"), local(X)` -> the url sources in order (`local()` is skipped:
/// no installed fonts here).
fn parse_src(t: &[Tok]) -> Vec<Src> {
    let mut out = Vec::new();
    for part in t.split(|x| matches!(x, Tok::Comma)) {
        let mut url = None;
        let mut format = String::new();
        let mut i = 0;
        while i < part.len() {
            match &part[i] {
                Tok::Url(u) => url = Some(u.clone()),
                Tok::Function(fun) if fun.eq_ignore_ascii_case("url") => {
                    if let Some(Tok::Str(u)) = part.get(i + 1) {
                        url = Some(u.clone());
                    }
                }
                Tok::Function(fun) if fun.eq_ignore_ascii_case("format") => {
                    if let Some(Tok::Str(s) | Tok::Ident(s)) = part[i + 1..].iter().find(|x| !x.is_ws()) {
                        format = s.to_ascii_lowercase();
                    }
                }
                Tok::Function(fun) if fun.eq_ignore_ascii_case("local") => {
                    url = None;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        if let Some(u) = url {
            if !u.is_empty() {
                out.push(Src { url: u, format });
            }
        }
    }
    out
}

/// `U+0000-00FF, U+0131, U+4??` -> inclusive ranges.
pub fn parse_ranges(s: &str) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for part in s.split(',') {
        let p = part.trim();
        let Some(h) = p.strip_prefix("U+").or_else(|| p.strip_prefix("u+")) else { continue };
        let (a, b) = match h.split_once('-') {
            Some((a, b)) => (u32::from_str_radix(a.trim(), 16).ok(), u32::from_str_radix(b.trim(), 16).ok()),
            None if h.contains('?') => (u32::from_str_radix(&h.replace('?', "0"), 16).ok(), u32::from_str_radix(&h.replace('?', "F"), 16).ok()),
            None => {
                let v = u32::from_str_radix(h.trim(), 16).ok();
                (v, v)
            }
        };
        if let (Some(a), Some(b)) = (a, b) {
            if a <= b && b <= 0x10FFFF {
                out.push((a, b));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- the families of the session

struct Registry {
    /// family keys, id = FIRST_WEB_FAMILY + index
    names: Vec<String>,
    /// the faces of each family (from every sheet that named it)
    faces: Vec<Vec<Rc<Face>>>,
}

struct Lock {
    busy: AtomicBool,
    reg: UnsafeCell<Registry>,
}

// (a spin lock: sheets are indexed and styles computed on core 0 and on the page script's core)
unsafe impl Sync for Lock {}

static REG: Lock = Lock { busy: AtomicBool::new(false), reg: UnsafeCell::new(Registry { names: Vec::new(), faces: Vec::new() }) };
/// Bumped when a face is registered.
static GEN: AtomicU32 = AtomicU32::new(0);
/// `settest webfonts off` (the host's switch): families are not named, text keeps the built-in faces.
pub static ENABLED: AtomicBool = AtomicBool::new(true);

fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    while REG.busy.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        core::hint::spin_loop();
    }
    let r = f(unsafe { &mut *REG.reg.get() });
    REG.busy.store(false, Ordering::Release);
    r
}

/// Registers a sheet's `@font-face` (its family gets an id; a face with the same sources is there only once).
pub fn register(face: &Rc<Face>) -> Option<u16> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    with(|r| {
        let i = match r.names.iter().position(|n| *n == face.family) {
            Some(i) => i,
            None => {
                if r.names.len() >= MAX_FAMILIES {
                    return None;
                }
                r.names.push(face.family.clone());
                r.faces.push(Vec::new());
                r.names.len() - 1
            }
        };
        let list = &mut r.faces[i];
        if !list.iter().any(|f| f.srcs == face.srcs && f.weight == face.weight && f.italic == face.italic && f.ranges == face.ranges) {
            // a family takes at most 64 faces (subsets x weights x styles)
            if list.len() < 64 {
                list.push(face.clone());
                GEN.fetch_add(1, Ordering::Relaxed);
            }
        }
        Some(FIRST_WEB_FAMILY + i as u16)
    })
}

/// The id of a family key some sheet named.
pub fn family_id(key: &str) -> Option<u16> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    with(|r| r.names.iter().position(|n| n == key).map(|i| FIRST_WEB_FAMILY + i as u16))
}

/// The faces of family `id`.
pub fn faces(id: u16) -> Vec<Rc<Face>> {
    if id < FIRST_WEB_FAMILY {
        return Vec::new();
    }
    with(|r| r.faces.get((id - FIRST_WEB_FAMILY) as usize).cloned().unwrap_or_default())
}

/// The name of family `id` (for logs).
pub fn family_name(id: u16) -> Option<String> {
    if id < FIRST_WEB_FAMILY {
        return None;
    }
    with(|r| r.names.get((id - FIRST_WEB_FAMILY) as usize).cloned())
}

pub fn generation() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// Bumped by the host when a font file arrived or went (text measures differently: `TextMeasure::generation`, a
/// layout pass may not take boxes from the one before).
static MEASURE_GEN: AtomicU32 = AtomicU32::new(0);
/// Bumped by the host when text in web fonts looks different (a file arrived, a `font-display` block period ended):
/// the signatures of that text change, so its rows are painted again.
static PAINT_GEN: AtomicU32 = AtomicU32::new(0);

pub fn measure_gen() -> u32 {
    MEASURE_GEN.load(Ordering::Relaxed)
}

pub fn paint_gen() -> u32 {
    PAINT_GEN.load(Ordering::Relaxed)
}

pub fn bump_measure() {
    MEASURE_GEN.fetch_add(1, Ordering::Relaxed);
}

pub fn bump_paint() {
    PAINT_GEN.fetch_add(1, Ordering::Relaxed);
}

/// Families named so far.
pub fn count() -> usize {
    with(|r| r.names.len())
}

/// The face of family `id` that CSS font matching gives for `weight` / `italic` and character `c`: faces whose
/// `unicode-range` holds `c`, the right style first, then the weight in range or the nearest one (CSS Fonts 4
/// 5.2: at 400-500 lighter first up to 500, below 400 lighter first, above 500 heavier first).
pub fn pick(faces: &[Rc<Face>], weight: u16, italic: bool, c: u32) -> Option<usize> {
    let mut best: Option<(usize, u32)> = None;
    for (i, f) in faces.iter().enumerate() {
        if !f.covers(c) {
            continue;
        }
        let style = if f.italic == italic { 0 } else { 1 };
        let (lo, hi) = f.weight;
        let dist = if weight >= lo && weight <= hi {
            0
        } else if weight < 400 {
            if hi < weight { (weight - hi) as u32 } else { 1000 + (lo - weight) as u32 }
        } else if weight <= 500 {
            if lo > weight && lo <= 500 { (lo - weight) as u32 } else if hi < weight { 500 + (weight - hi) as u32 } else { 1000 + (lo - weight) as u32 }
        } else if lo > weight {
            (lo - weight) as u32
        } else {
            1000 + (weight - hi) as u32
        };
        let score = style * 10_000 + dist;
        if best.map(|b| score < b.1).unwrap_or(true) {
            best = Some((i, score));
        }
    }
    best.map(|b| b.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::{parse_stylesheet_at, MediaEnv, Origin, RuleIndex, Rule};

    #[test]
    fn font_face_rules_and_families() {
        let css = "@font-face { font-family: 'Onest Test'; src: url(/f/onest.woff2) format('woff2'), url(onest.woff) format(\"woff\"), local(Onest); \
                   font-weight: 100 900; font-display: swap; unicode-range: U+0000-00FF, U+0131, U+04??, U+1E00-1EFF }\
                   @font-face { font-family: \"Onest Test\"; font-style: italic; src: url(onest-i.ttf) }\
                   @media (max-width: 100px) { @font-face { font-family: NeverSeen; src: url(x.woff2) } }\
                   p { font-family: 'Onest Test', Georgia, serif }";
        let sh = parse_stylesheet_at(css, "https://site.test/css/main.css");
        let faces: Vec<_> = sh.rules.iter().filter_map(|r| if let Rule::FontFace(f) = r { Some(f.clone()) } else { None }).collect();
        assert_eq!(faces.len(), 2);
        let f = &faces[0];
        assert_eq!(f.family, "onest test");
        assert_eq!(f.srcs.len(), 2, "{:?}", f.srcs);
        assert_eq!(f.srcs[0].url, "https://site.test/f/onest.woff2");
        assert_eq!(f.srcs[0].format, "woff2");
        assert_eq!(f.srcs[1].url, "https://site.test/css/onest.woff");
        assert_eq!(f.weight, (100, 900));
        assert_eq!(f.display, Display::Swap);
        assert_eq!(f.ranges, alloc::vec![(0, 0xFF), (0x131, 0x131), (0x400, 0x4FF), (0x1E00, 0x1EFF)]);
        assert!(faces[1].italic);
        let env = MediaEnv { width: 800.0, height: 600.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&sh, Origin::Author, &env);
        assert_eq!(idx.font_faces, 2);
        let id = family_id("onest test").expect("registered");
        assert!(id >= FIRST_WEB_FAMILY);
        assert!(family_id("neverseen").is_none(), "a face in a media query that does not match");
        assert_eq!(faces_of_test(id), 2);
        // the cascade names the family, the face behind it from the names after it
        let (fam, fb) = crate::css::style::family_of(&crate::css::tokenizer::tokenize("'Onest Test', Georgia, serif"));
        assert_eq!(fam, id);
        assert_eq!(fb as u16, crate::css::style::FAMILY_SERIF);
        // a name we stand in for before it wins
        let (fam, _) = crate::css::style::family_of(&crate::css::tokenizer::tokenize("Arial, 'Onest Test'"));
        assert_eq!(fam, crate::css::style::FAMILY_ARIAL);
    }

    fn faces_of_test(id: u16) -> usize {
        faces(id).len()
    }

    #[test]
    fn weight_matching() {
        let mk = |w: (u16, u16), it: bool| Rc::new(Face { family: String::from("x"), srcs: Vec::new(), weight: w, italic: it, ranges: Vec::new(), display: Display::Auto });
        let fs = alloc::vec![mk((300, 300), false), mk((400, 400), false), mk((700, 700), false), mk((400, 400), true)];
        assert_eq!(pick(&fs, 400, false, 65), Some(1));
        assert_eq!(pick(&fs, 500, false, 65), Some(1), "500 falls back lighter (none up to 500)");
        assert_eq!(pick(&fs, 600, false, 65), Some(2), "600 heavier first");
        assert_eq!(pick(&fs, 200, false, 65), Some(0), "200 lighter first, then the nearest heavier");
        assert_eq!(pick(&fs, 400, true, 65), Some(3));
        assert_eq!(pick(&fs, 700, true, 65), Some(3), "the style before the weight");
        let var = alloc::vec![mk((100, 900), false)];
        assert_eq!(pick(&var, 650, false, 65), Some(0));
        let mut sub = (*mk((400, 400), false)).clone();
        sub.ranges = alloc::vec![(0x400, 0x4FF)];
        assert_eq!(pick(&[Rc::new(sub)], 400, false, 65), None, "outside its unicode-range");
    }
}
