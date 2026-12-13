//! CSS animations and transitions.
//!
//! The cascade gives an element its `animation-*` / `transition-*` lists (`AnimLists`, `TransLists`) and the rule
//! index the `@keyframes` (`Keyframes`). A page's `Animator` follows them: `sync` after every restyle starts and
//! stops the CSS animations and starts a transition where a transitioned property changed, `styles_at` works out
//! the animated values at a time and `apply_to_boxes` puts them on the boxes of the last layout, so the host only
//! builds a new display list - the properties that move are the ones that do not move boxes: opacity, colours,
//! transform, filter, box-shadow, visibility (a layout property keeps its own value).
//!
//! Whole numbers are not needed here (no per-pixel work), but no `f32` methods either: they are wrong on i686.

use crate::css::style::{ComputedStyle, Display, Filter, Shadow, Styles, TransformFn};
use crate::css::tokenizer::Tok;
use crate::css::values::{fabs, floorf, fmax, fmin, round_i, Color, Len};
use crate::css::{Decl, MediaEnv};
use crate::dom::{Document, NodeId, NONE};
use crate::layout::{BoxId, LayoutResult};
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc as Rc;
use alloc::vec::Vec;

// ---------------------------------------------------------------- timing functions

/// An easing function (`animation-timing-function` / `transition-timing-function`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    Linear,
    Bezier(f32, f32, f32, f32),
    /// `steps(n, position)`: 0 jump-end, 1 jump-start, 2 jump-none, 3 jump-both
    Steps(u32, u8),
}

fn clamp01(x: f32) -> f32 {
    fmax(0.0, fmin(1.0, x))
}

impl Timing {
    pub const EASE: Timing = Timing::Bezier(0.25, 0.1, 0.25, 1.0);

    /// One easing function (its tokens).
    pub fn parse(t: &[Tok]) -> Option<Timing> {
        let t = trim(t);
        match t.first()? {
            Tok::Ident(n) if t.len() == 1 => Some(match n.to_ascii_lowercase().as_str() {
                "linear" => Timing::Linear,
                "ease" => Timing::EASE,
                "ease-in" => Timing::Bezier(0.42, 0.0, 1.0, 1.0),
                "ease-out" => Timing::Bezier(0.0, 0.0, 0.58, 1.0),
                "ease-in-out" => Timing::Bezier(0.42, 0.0, 0.58, 1.0),
                "step-start" => Timing::Steps(1, 1),
                "step-end" => Timing::Steps(1, 0),
                _ => return None,
            }),
            Tok::Function(f) => {
                let f = f.to_ascii_lowercase();
                let mut nums: Vec<f32> = Vec::new();
                let mut word = String::new();
                for k in &t[1..] {
                    match k {
                        Tok::Number(v, _) => nums.push(*v),
                        Tok::Percentage(v) => nums.push(*v / 100.0),
                        Tok::Ident(w) => word = w.to_ascii_lowercase(),
                        _ => {}
                    }
                }
                match f.as_str() {
                    "cubic-bezier" if nums.len() == 4 => Some(Timing::Bezier(clamp01(nums[0]), nums[1], clamp01(nums[2]), nums[3])),
                    "steps" if !nums.is_empty() && nums[0] >= 1.0 => {
                        let pos = match word.as_str() {
                            "jump-start" | "start" => 1,
                            "jump-none" => 2,
                            "jump-both" => 3,
                            _ => 0,
                        };
                        Some(Timing::Steps(nums[0] as u32, pos))
                    }
                    // `linear(...)` stops: taken as a straight line
                    "linear" => Some(Timing::Linear),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The eased progress at `x` (0..1).
    pub fn at(&self, x: f32) -> f32 {
        let x = clamp01(x);
        match *self {
            Timing::Linear => x,
            Timing::Bezier(x1, y1, x2, y2) => bezier(x1, y1, x2, y2, x),
            Timing::Steps(n, pos) => {
                // CSS Easing 1, "step easing functions"
                let n = n.max(1) as f32;
                let mut step = floorf(x * n);
                if pos == 1 || pos == 3 {
                    step += 1.0;
                }
                let jumps = match pos {
                    2 => fmax(1.0, n - 1.0),
                    3 => n + 1.0,
                    _ => n,
                };
                fmax(0.0, fmin(step, jumps)) / jumps
            }
        }
    }
}

/// The y of a cubic Bezier easing curve at x (Newton steps, then halving).
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let (ax, bx, cx) = (1.0 + 3.0 * x1 - 3.0 * x2, 3.0 * x2 - 6.0 * x1, 3.0 * x1);
    let (ay, by, cy) = (1.0 + 3.0 * y1 - 3.0 * y2, 3.0 * y2 - 6.0 * y1, 3.0 * y1);
    let fx = |t: f32| ((ax * t + bx) * t + cx) * t;
    let fy = |t: f32| ((ay * t + by) * t + cy) * t;
    let dx = |t: f32| (3.0 * ax * t + 2.0 * bx) * t + cx;
    let mut t = x;
    for _ in 0..8 {
        let e = fx(t) - x;
        if fabs(e) < 1e-5 {
            return fy(t);
        }
        let d = dx(t);
        if fabs(d) < 1e-6 {
            break;
        }
        t -= e / d;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    t = x;
    for _ in 0..32 {
        let v = fx(t);
        if fabs(v - x) < 1e-5 {
            break;
        }
        if v < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    fy(t)
}

// ---------------------------------------------------------------- the lists of the cascade

fn trim(t: &[Tok]) -> &[Tok] {
    let mut a = 0;
    let mut z = t.len();
    while a < z && t[a].is_ws() {
        a += 1;
    }
    while z > a && t[z - 1].is_ws() {
        z -= 1;
    }
    &t[a..z]
}

/// The comma-separated items of a list value (commas inside functions do not count).
fn items(t: &[Tok]) -> Vec<&[Tok]> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, k) in t.iter().enumerate() {
        match k {
            Tok::Function(_) | Tok::LParen => depth += 1,
            Tok::RParen => depth -= 1,
            Tok::Comma if depth == 0 => {
                out.push(trim(&t[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(trim(&t[start..]));
    out
}

/// The space-separated component values of one item (a function with its arguments is one).
fn parts(t: &[Tok]) -> Vec<&[Tok]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if t[i].is_ws() {
            i += 1;
            continue;
        }
        let start = i;
        if matches!(t[i], Tok::Function(_)) {
            let mut depth = 0i32;
            while i < t.len() {
                match t[i] {
                    Tok::Function(_) | Tok::LParen => depth += 1,
                    Tok::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        } else {
            i += 1;
        }
        out.push(&t[start..i]);
    }
    out
}

/// A time in ms (`2s`, `150ms`, `0`).
fn time_ms(t: &[Tok]) -> Option<f32> {
    match t {
        [Tok::Dimension(v, u)] => match u.to_ascii_lowercase().as_str() {
            "s" => Some(*v * 1000.0),
            "ms" => Some(*v),
            _ => None,
        },
        [Tok::Number(v, _)] if *v == 0.0 => Some(0.0),
        _ => None,
    }
}

fn ident(t: &[Tok]) -> Option<String> {
    match t {
        [Tok::Ident(n)] => Some(n.to_ascii_lowercase()),
        _ => None,
    }
}

/// `animation-*`: one list per longhand, as the cascade left them (the names decide how many animations; the other
/// lists repeat).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AnimLists {
    /// "" = `none`
    pub names: Vec<String>,
    pub dur: Vec<f32>,
    pub delay: Vec<f32>,
    /// `infinite` = f32::INFINITY
    pub iter: Vec<f32>,
    /// 0 normal, 1 reverse, 2 alternate, 3 alternate-reverse
    pub dir: Vec<u8>,
    /// 0 none, 1 forwards, 2 backwards, 3 both
    pub fill: Vec<u8>,
    pub timing: Vec<Timing>,
    pub paused: Vec<bool>,
}

/// One animation of an element's lists.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimItem {
    pub name: String,
    pub dur: f32,
    pub delay: f32,
    pub iter: f32,
    pub dir: u8,
    pub fill: u8,
    pub timing: Timing,
    pub paused: bool,
}

fn cyc<T: Copy>(v: &[T], i: usize, d: T) -> T {
    if v.is_empty() {
        d
    } else {
        v[i % v.len()]
    }
}

fn dir_kw(k: &str) -> Option<u8> {
    Some(match k {
        "normal" => 0,
        "reverse" => 1,
        "alternate" => 2,
        "alternate-reverse" => 3,
        _ => return None,
    })
}

fn fill_kw(k: &str) -> Option<u8> {
    Some(match k {
        "none" => 0,
        "forwards" => 1,
        "backwards" => 2,
        "both" => 3,
        _ => return None,
    })
}

fn timing_kw(k: &str) -> bool {
    matches!(k, "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end")
}

impl AnimLists {
    /// The `animation` shorthand.
    pub fn parse_shorthand(v: &[Tok]) -> Option<AnimLists> {
        let mut a = AnimLists::default();
        for it in items(v) {
            let (mut dur, mut delay, mut iter, mut dir, mut fill, mut timing, mut paused, mut name) = (None, None, None, None, None, None, None, None);
            for p in parts(it) {
                if let Some(ms) = time_ms(p) {
                    if dur.is_none() {
                        dur = Some(ms);
                    } else {
                        delay = Some(ms);
                    }
                    continue;
                }
                match p {
                    [Tok::Number(n, _)] if *n >= 0.0 && iter.is_none() => iter = Some(*n),
                    [Tok::Function(_), ..] if timing.is_none() => timing = Some(Timing::parse(p)?),
                    [Tok::Str(s)] if name.is_none() => name = Some(s.clone()),
                    [Tok::Ident(w)] => {
                        let k = w.to_ascii_lowercase();
                        if timing.is_none() && timing_kw(&k) {
                            timing = Timing::parse(p);
                        } else if iter.is_none() && k == "infinite" {
                            iter = Some(f32::INFINITY);
                        } else if dir.is_none() && dir_kw(&k).is_some() {
                            dir = dir_kw(&k);
                        } else if fill.is_none() && k != "none" && fill_kw(&k).is_some() {
                            fill = fill_kw(&k);
                        } else if paused.is_none() && (k == "running" || k == "paused") {
                            paused = Some(k == "paused");
                        } else if name.is_none() {
                            name = Some(if k == "none" { String::new() } else { w.clone() });
                        } else if fill.is_none() && k == "none" {
                            fill = Some(0);
                        } else {
                            return None;
                        }
                    }
                    _ => return None,
                }
            }
            a.names.push(name.unwrap_or_default());
            a.dur.push(dur.unwrap_or(0.0));
            a.delay.push(delay.unwrap_or(0.0));
            a.iter.push(iter.unwrap_or(1.0));
            a.dir.push(dir.unwrap_or(0));
            a.fill.push(fill.unwrap_or(0));
            a.timing.push(timing.unwrap_or(Timing::EASE));
            a.paused.push(paused.unwrap_or(false));
        }
        Some(a)
    }

    /// One `animation-*` longhand (without the `-webkit-`); false = not a valid value.
    pub fn set_longhand(&mut self, name: &str, v: &[Tok]) -> bool {
        let list = items(v);
        match name {
            "animation-name" => {
                let mut out = Vec::new();
                for it in list {
                    match it {
                        [Tok::Ident(n)] => out.push(if n.eq_ignore_ascii_case("none") { String::new() } else { n.clone() }),
                        [Tok::Str(s)] => out.push(s.clone()),
                        _ => return false,
                    }
                }
                self.names = out;
            }
            "animation-duration" | "animation-delay" => {
                let mut out = Vec::new();
                for it in list {
                    match time_ms(it) {
                        Some(ms) => out.push(ms),
                        None if ident(it).as_deref() == Some("auto") => out.push(0.0),
                        None => return false,
                    }
                }
                if name == "animation-duration" {
                    self.dur = out;
                } else {
                    self.delay = out;
                }
            }
            "animation-iteration-count" => {
                let mut out = Vec::new();
                for it in list {
                    match it {
                        [Tok::Number(n, _)] if *n >= 0.0 => out.push(*n),
                        _ if ident(it).as_deref() == Some("infinite") => out.push(f32::INFINITY),
                        _ => return false,
                    }
                }
                self.iter = out;
            }
            "animation-direction" => {
                let Some(out) = list.iter().map(|it| ident(it).and_then(|k| dir_kw(&k))).collect::<Option<Vec<u8>>>() else { return false };
                self.dir = out;
            }
            "animation-fill-mode" => {
                let Some(out) = list.iter().map(|it| ident(it).and_then(|k| fill_kw(&k))).collect::<Option<Vec<u8>>>() else { return false };
                self.fill = out;
            }
            "animation-timing-function" => {
                let Some(out) = list.iter().map(|it| Timing::parse(it)).collect::<Option<Vec<Timing>>>() else { return false };
                self.timing = out;
            }
            "animation-play-state" => {
                let Some(out) = list.iter().map(|it| ident(it).and_then(|k| if k == "paused" { Some(true) } else if k == "running" { Some(false) } else { None })).collect::<Option<Vec<bool>>>() else { return false };
                self.paused = out;
            }
            _ => return false,
        }
        true
    }

    /// Animation `i` (the lists other than the names repeat).
    pub fn item(&self, i: usize) -> AnimItem {
        AnimItem {
            name: self.names.get(i).cloned().unwrap_or_default(),
            dur: fmax(0.0, cyc(&self.dur, i, 0.0)),
            delay: cyc(&self.delay, i, 0.0),
            iter: fmax(0.0, cyc(&self.iter, i, 1.0)),
            dir: cyc(&self.dir, i, 0),
            fill: cyc(&self.fill, i, 0),
            timing: cyc(&self.timing, i, Timing::EASE),
            paused: cyc(&self.paused, i, false),
        }
    }

    /// Some animation names something.
    pub fn any(&self) -> bool {
        self.names.iter().any(|n| !n.is_empty())
    }
}

/// `transition-*` lists.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TransLists {
    /// lowercase property names, `all`, `none`
    pub props: Vec<String>,
    pub dur: Vec<f32>,
    pub delay: Vec<f32>,
    pub timing: Vec<Timing>,
}

/// How one property changes (`TransLists::for_prop`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransItem {
    pub dur: f32,
    pub delay: f32,
    pub timing: Timing,
}

impl TransLists {
    /// The `transition` shorthand.
    pub fn parse_shorthand(v: &[Tok]) -> Option<TransLists> {
        let mut t = TransLists::default();
        for it in items(v) {
            let (mut prop, mut dur, mut delay, mut timing) = (None, None, None, None);
            for p in parts(it) {
                if let Some(ms) = time_ms(p) {
                    if dur.is_none() {
                        dur = Some(ms);
                    } else {
                        delay = Some(ms);
                    }
                    continue;
                }
                match p {
                    [Tok::Function(_), ..] if timing.is_none() => timing = Some(Timing::parse(p)?),
                    [Tok::Ident(w)] => {
                        let k = w.to_ascii_lowercase();
                        if timing.is_none() && timing_kw(&k) {
                            timing = Timing::parse(p);
                        } else if prop.is_none() {
                            prop = Some(k);
                        } else if k == "allow-discrete" || k == "normal" {
                            // transition-behavior: nothing here moves discretely
                        } else {
                            return None;
                        }
                    }
                    _ => return None,
                }
            }
            t.props.push(prop.unwrap_or_else(|| String::from("all")));
            t.dur.push(dur.unwrap_or(0.0));
            t.delay.push(delay.unwrap_or(0.0));
            t.timing.push(timing.unwrap_or(Timing::EASE));
        }
        Some(t)
    }

    /// One `transition-*` longhand (without the `-webkit-`).
    pub fn set_longhand(&mut self, name: &str, v: &[Tok]) -> bool {
        let list = items(v);
        match name {
            "transition-property" => {
                let Some(out) = list.iter().map(|it| ident(it)).collect::<Option<Vec<String>>>() else { return false };
                self.props = out;
            }
            "transition-duration" | "transition-delay" => {
                let Some(out) = list.iter().map(|it| time_ms(it)).collect::<Option<Vec<f32>>>() else { return false };
                if name == "transition-duration" {
                    self.dur = out;
                } else {
                    self.delay = out;
                }
            }
            "transition-timing-function" => {
                let Some(out) = list.iter().map(|it| Timing::parse(it)).collect::<Option<Vec<Timing>>>() else { return false };
                self.timing = out;
            }
            "transition-behavior" => {}
            _ => return false,
        }
        true
    }

    /// How property `p` changes (the last item naming it or `all`), None = it does not.
    pub fn for_prop(&self, p: Prop) -> Option<TransItem> {
        let mut out = None;
        for (i, name) in self.props.iter().enumerate() {
            let hit = name == "all" || props_of(name).contains(&p);
            if hit {
                out = Some(TransItem { dur: fmax(0.0, cyc(&self.dur, i, 0.0)), delay: cyc(&self.delay, i, 0.0), timing: cyc(&self.timing, i, Timing::EASE) });
            }
        }
        out.filter(|t| t.dur > 0.0)
    }
}

// ---------------------------------------------------------------- keyframes

/// `@keyframes name { ... }`.
#[derive(Clone, Debug)]
pub struct Keyframes {
    pub name: String,
    /// in offset order
    pub frames: Vec<Frame>,
}

/// One keyframe: where (0..1), its declarations and its own easing.
#[derive(Clone, Debug)]
pub struct Frame {
    pub at: f32,
    pub decls: Rc<Vec<Decl>>,
    pub timing: Option<Timing>,
}

impl Keyframes {
    /// Keyframes from (offsets, declarations) blocks, in their order in the sheet.
    pub fn new(name: String, blocks: Vec<(Vec<f32>, Vec<Decl>)>) -> Keyframes {
        let mut frames: Vec<Frame> = Vec::new();
        for (offs, decls) in blocks {
            let timing = decls.iter().rev().find(|d| d.name == "animation-timing-function").and_then(|d| Timing::parse(&d.value));
            let decls: Vec<Decl> = decls.into_iter().filter(|d| !d.name.starts_with("animation") && !d.important).collect();
            let decls = Rc::new(decls);
            for at in offs {
                if (0.0..=1.0).contains(&at) {
                    frames.push(Frame { at, decls: decls.clone(), timing });
                }
            }
        }
        // stable: blocks at the same offset keep their order (a later one wins)
        frames.sort_by(|a, b| a.at.partial_cmp(&b.at).unwrap_or(core::cmp::Ordering::Equal));
        Keyframes { name, frames }
    }

    /// The properties the keyframes move.
    fn props(&self) -> Vec<Prop> {
        let mut out: Vec<Prop> = Vec::new();
        for f in &self.frames {
            for d in f.decls.iter() {
                for &p in props_of(&d.name) {
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
        out
    }
}

/// A keyframe selector: `from`, `to`, `N%` (several separated by commas).
pub fn keyframe_offsets(t: &[Tok]) -> Vec<f32> {
    let mut out = Vec::new();
    for it in items(t) {
        match it {
            [Tok::Ident(w)] if w.eq_ignore_ascii_case("from") => out.push(0.0),
            [Tok::Ident(w)] if w.eq_ignore_ascii_case("to") => out.push(1.0),
            [Tok::Percentage(p)] => out.push(*p / 100.0),
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------- properties and values

/// A property an animation or a transition can move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Prop {
    Opacity,
    Color,
    Background,
    BorderColor,
    OutlineColor,
    Transform,
    Filter,
    Shadow,
    Visibility,
}

pub const ALL_PROPS: [Prop; 9] = [Prop::Opacity, Prop::Color, Prop::Background, Prop::BorderColor, Prop::OutlineColor, Prop::Transform, Prop::Filter, Prop::Shadow, Prop::Visibility];

impl Prop {
    fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

/// The properties a declaration (or a `transition-property` name) sets.
pub fn props_of(name: &str) -> &'static [Prop] {
    match name {
        "opacity" => &[Prop::Opacity],
        "color" => &[Prop::Color],
        "background" | "background-color" => &[Prop::Background],
        "border" | "border-color" | "border-top" | "border-right" | "border-bottom" | "border-left" | "border-block" | "border-inline" => &[Prop::BorderColor],
        "outline" | "outline-color" => &[Prop::OutlineColor],
        "transform" | "-webkit-transform" => &[Prop::Transform],
        "filter" | "-webkit-filter" => &[Prop::Filter],
        "box-shadow" | "-webkit-box-shadow" => &[Prop::Shadow],
        "visibility" => &[Prop::Visibility],
        n if n.starts_with("border-") && n.ends_with("-color") => &[Prop::BorderColor],
        _ => &[],
    }
}

/// A value of a `Prop`.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    F(f32),
    C(Color),
    C4([Color; 4]),
    T(Vec<TransformFn>),
    Fl(Vec<Filter>),
    Sh(Vec<Shadow>),
    B(bool),
}

fn transform_list(s: &ComputedStyle) -> Vec<TransformFn> {
    if let Some(e) = s.fx.as_deref() {
        if !e.transform.is_empty() {
            return e.transform.clone();
        }
    }
    let t = s.translate;
    if t[0] != (0.0, 0.0) || t[1] != (0.0, 0.0) {
        return alloc::vec![TransformFn::Translate(Len::Val(t[0].0, t[0].1 / 100.0), Len::Val(t[1].0, t[1].1 / 100.0))];
    }
    Vec::new()
}

/// The value of `p` in style `s` (colours resolved: `currentColor` = its colour).
pub fn get(s: &ComputedStyle, p: Prop) -> Val {
    match p {
        Prop::Opacity => Val::F(s.opacity),
        Prop::Color => Val::C(s.color),
        Prop::Background => Val::C(s.bg_color),
        Prop::BorderColor => Val::C4([s.border_color_of(0), s.border_color_of(1), s.border_color_of(2), s.border_color_of(3)]),
        Prop::OutlineColor => Val::C(s.outline_color.unwrap_or(s.color)),
        Prop::Transform => Val::T(transform_list(s)),
        Prop::Filter => Val::Fl(s.fx.as_ref().map(|e| e.filters.clone()).unwrap_or_default()),
        Prop::Shadow => Val::Sh(s.shadows.as_ref().map(|v| v.iter().map(|sh| Shadow { color: Some(sh.color.unwrap_or(s.color)), ..*sh }).collect()).unwrap_or_default()),
        Prop::Visibility => Val::B(s.visible),
    }
}

/// Puts value `v` of `p` into style `s`.
pub fn set(s: &mut ComputedStyle, p: Prop, v: &Val) {
    match (p, v) {
        (Prop::Opacity, Val::F(x)) => s.opacity = clamp01(*x),
        (Prop::Color, Val::C(c)) => s.color = *c,
        (Prop::Background, Val::C(c)) => s.bg_color = *c,
        (Prop::BorderColor, Val::C4(c)) => s.border_color = [Some(c[0]), Some(c[1]), Some(c[2]), Some(c[3])],
        (Prop::OutlineColor, Val::C(c)) => s.outline_color = Some(*c),
        (Prop::Transform, Val::T(list)) => {
            let moves = list.iter().all(|f| matches!(f, TransformFn::Translate(..)));
            s.transform_hidden = list.iter().any(|f| matches!(f, TransformFn::Scale(x, y) if fabs(*x) < 0.0005 || fabs(*y) < 0.0005));
            if moves {
                let mut t = [(0.0f32, 0.0f32); 2];
                for f in list {
                    if let TransformFn::Translate(a, b) = f {
                        if let Len::Val(px, pc) = a {
                            t[0].0 += *px;
                            t[0].1 += *pc * 100.0;
                        }
                        if let Len::Val(px, pc) = b {
                            t[1].0 += *px;
                            t[1].1 += *pc * 100.0;
                        }
                    }
                }
                s.translate = t;
                if s.fx.as_ref().map_or(false, |e| !e.transform.is_empty()) {
                    s.fx_mut().transform = Vec::new();
                    s.fx_settle();
                }
            } else {
                s.translate = [(0.0, 0.0); 2];
                s.fx_mut().transform = list.clone();
            }
        }
        (Prop::Filter, Val::Fl(list)) => {
            s.blur = list.iter().map(|f| if let Filter::Blur(b) = f { *b } else { 0.0 }).fold(0.0, fmax);
            s.fx_mut().filters = list.clone();
            s.fx_settle();
        }
        (Prop::Shadow, Val::Sh(list)) => {
            s.box_shadow = !list.is_empty();
            s.shadows = if list.is_empty() { None } else { Some(Rc::new(list.clone())) };
        }
        (Prop::Visibility, Val::B(b)) => s.visible = *b,
        _ => {}
    }
}

fn lerpf(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Colours mixed with their alpha (premultiplied, as browsers do).
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let (aa, ba) = (a.a as f32 / 255.0, b.a as f32 / 255.0);
    let al = lerpf(aa, ba, t);
    if al <= 0.0 {
        return Color { r: 0, g: 0, b: 0, a: 0 };
    }
    let ch = |x: u8, y: u8| -> u8 {
        let v = lerpf(x as f32 * aa, y as f32 * ba, t) / al;
        round_i(fmax(0.0, fmin(255.0, v))) as u8
    };
    Color { r: ch(a.r, b.r), g: ch(a.g, b.g), b: ch(a.b, b.b), a: round_i(fmax(0.0, fmin(255.0, al * 255.0))) as u8 }
}

fn lerp_len(a: &Len, b: &Len, t: f32) -> Len {
    match (a, b) {
        (Len::Val(p, c), Len::Val(q, d)) => Len::Val(lerpf(*p, *q, t), lerpf(*c, *d, t)),
        _ => {
            if t < 0.5 {
                *a
            } else {
                *b
            }
        }
    }
}

fn same_kind_t(a: &TransformFn, b: &TransformFn) -> bool {
    core::mem::discriminant(a) == core::mem::discriminant(b)
}

fn identity_t(f: &TransformFn) -> TransformFn {
    match f {
        TransformFn::Translate(..) => TransformFn::Translate(Len::ZERO, Len::ZERO),
        TransformFn::Scale(..) => TransformFn::Scale(1.0, 1.0),
        TransformFn::Rotate(_) => TransformFn::Rotate(0.0),
        TransformFn::Skew(..) => TransformFn::Skew(0.0, 0.0),
        TransformFn::Matrix(_) => TransformFn::Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    }
}

fn lerp_t(a: &TransformFn, b: &TransformFn, t: f32) -> TransformFn {
    match (a, b) {
        (TransformFn::Translate(x0, y0), TransformFn::Translate(x1, y1)) => TransformFn::Translate(lerp_len(x0, x1, t), lerp_len(y0, y1, t)),
        (TransformFn::Scale(x0, y0), TransformFn::Scale(x1, y1)) => TransformFn::Scale(lerpf(*x0, *x1, t), lerpf(*y0, *y1, t)),
        (TransformFn::Rotate(r0), TransformFn::Rotate(r1)) => TransformFn::Rotate(lerpf(*r0, *r1, t)),
        (TransformFn::Skew(x0, y0), TransformFn::Skew(x1, y1)) => TransformFn::Skew(lerpf(*x0, *x1, t), lerpf(*y0, *y1, t)),
        (TransformFn::Matrix(m0), TransformFn::Matrix(m1)) => {
            let mut m = [0.0f32; 6];
            for i in 0..6 {
                m[i] = lerpf(m0[i], m1[i], t);
            }
            TransformFn::Matrix(m)
        }
        _ => {
            if t < 0.5 {
                *a
            } else {
                *b
            }
        }
    }
}

/// Two transform lists between each other: function by function when they are of the same kinds (the shorter one
/// filled with "nothing" functions of the longer one's kinds), else they swap halfway.
fn lerp_transforms(a: &[TransformFn], b: &[TransformFn], t: f32) -> Vec<TransformFn> {
    let n = a.len().max(b.len());
    let common = a.iter().zip(b.iter()).all(|(x, y)| same_kind_t(x, y));
    if !common {
        return if t < 0.5 { a.to_vec() } else { b.to_vec() };
    }
    (0..n)
        .map(|i| {
            let x = a.get(i).copied().unwrap_or_else(|| identity_t(&b[i]));
            let y = b.get(i).copied().unwrap_or_else(|| identity_t(&a[i]));
            lerp_t(&x, &y, t)
        })
        .collect()
}

fn identity_f(f: &Filter) -> Filter {
    match f {
        Filter::Blur(_) => Filter::Blur(0.0),
        Filter::Brightness(_) => Filter::Brightness(1.0),
        Filter::Contrast(_) => Filter::Contrast(1.0),
        Filter::Grayscale(_) => Filter::Grayscale(0.0),
        Filter::Invert(_) => Filter::Invert(0.0),
        Filter::Opacity(_) => Filter::Opacity(1.0),
        Filter::Saturate(_) => Filter::Saturate(1.0),
        Filter::Sepia(_) => Filter::Sepia(0.0),
        Filter::HueRotate(_) => Filter::HueRotate(0.0),
        Filter::DropShadow { .. } => Filter::DropShadow { dx: 0.0, dy: 0.0, blur: 0.0, color: Some(Color { r: 0, g: 0, b: 0, a: 0 }) },
    }
}

fn lerp_f(a: &Filter, b: &Filter, t: f32) -> Option<Filter> {
    Some(match (a, b) {
        (Filter::Blur(x), Filter::Blur(y)) => Filter::Blur(lerpf(*x, *y, t)),
        (Filter::Brightness(x), Filter::Brightness(y)) => Filter::Brightness(lerpf(*x, *y, t)),
        (Filter::Contrast(x), Filter::Contrast(y)) => Filter::Contrast(lerpf(*x, *y, t)),
        (Filter::Grayscale(x), Filter::Grayscale(y)) => Filter::Grayscale(lerpf(*x, *y, t)),
        (Filter::Invert(x), Filter::Invert(y)) => Filter::Invert(lerpf(*x, *y, t)),
        (Filter::Opacity(x), Filter::Opacity(y)) => Filter::Opacity(lerpf(*x, *y, t)),
        (Filter::Saturate(x), Filter::Saturate(y)) => Filter::Saturate(lerpf(*x, *y, t)),
        (Filter::Sepia(x), Filter::Sepia(y)) => Filter::Sepia(lerpf(*x, *y, t)),
        (Filter::HueRotate(x), Filter::HueRotate(y)) => Filter::HueRotate(lerpf(*x, *y, t)),
        (Filter::DropShadow { dx: a0, dy: b0, blur: c0, color: d0 }, Filter::DropShadow { dx: a1, dy: b1, blur: c1, color: d1 }) => {
            let k = Color { r: 0, g: 0, b: 0, a: 255 };
            Filter::DropShadow { dx: lerpf(*a0, *a1, t), dy: lerpf(*b0, *b1, t), blur: lerpf(*c0, *c1, t), color: Some(mix(d0.unwrap_or(k), d1.unwrap_or(k), t)) }
        }
        _ => return None,
    })
}

fn lerp_filters(a: &[Filter], b: &[Filter], t: f32) -> Vec<Filter> {
    let n = a.len().max(b.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or_else(|| identity_f(&b[i]));
        let y = b.get(i).copied().unwrap_or_else(|| identity_f(&a[i]));
        match lerp_f(&x, &y, t) {
            Some(f) => out.push(f),
            None => return if t < 0.5 { a.to_vec() } else { b.to_vec() },
        }
    }
    out
}

fn lerp_shadows(a: &[Shadow], b: &[Shadow], t: f32) -> Vec<Shadow> {
    let n = a.len().max(b.len());
    let none = |s: &Shadow| Shadow { dx: 0.0, dy: 0.0, blur: 0.0, spread: 0.0, color: Some(Color { r: 0, g: 0, b: 0, a: 0 }), inset: s.inset };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or_else(|| none(&b[i]));
        let y = b.get(i).copied().unwrap_or_else(|| none(&a[i]));
        if x.inset != y.inset {
            return if t < 0.5 { a.to_vec() } else { b.to_vec() };
        }
        let k = Color { r: 0, g: 0, b: 0, a: 255 };
        out.push(Shadow {
            dx: lerpf(x.dx, y.dx, t),
            dy: lerpf(x.dy, y.dy, t),
            blur: fmax(0.0, lerpf(x.blur, y.blur, t)),
            spread: lerpf(x.spread, y.spread, t),
            color: Some(mix(x.color.unwrap_or(k), y.color.unwrap_or(k), t)),
            inset: x.inset,
        });
    }
    // fully transparent leftovers are not drawn
    out.retain(|s| s.color.map(|c| c.a > 0).unwrap_or(true));
    out
}

/// The value `t` of the way from `a` to `b` (t may leave 0..1 with an overshooting easing).
pub fn lerp(a: &Val, b: &Val, t: f32) -> Val {
    match (a, b) {
        (Val::F(x), Val::F(y)) => Val::F(lerpf(*x, *y, t)),
        (Val::C(x), Val::C(y)) => Val::C(mix(*x, *y, clamp01(t))),
        (Val::C4(x), Val::C4(y)) => Val::C4([mix(x[0], y[0], clamp01(t)), mix(x[1], y[1], clamp01(t)), mix(x[2], y[2], clamp01(t)), mix(x[3], y[3], clamp01(t))]),
        (Val::T(x), Val::T(y)) => Val::T(lerp_transforms(x, y, t)),
        (Val::Fl(x), Val::Fl(y)) => Val::Fl(lerp_filters(x, y, t)),
        (Val::Sh(x), Val::Sh(y)) => Val::Sh(lerp_shadows(x, y, t)),
        // visible during the whole change when one end is (CSS: visibility)
        (Val::B(x), Val::B(y)) => Val::B(if t <= 0.0 { *x } else if t >= 1.0 { *y } else { *x || *y }),
        _ => {
            if t < 0.5 {
                a.clone()
            } else {
                b.clone()
            }
        }
    }
}

// ---------------------------------------------------------------- the animator

/// An event for the page's scripts (`animationstart` / `animationiteration` / `animationend` / `transitionend`).
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub node: NodeId,
    pub kind: &'static str,
    /// the animation's name / the property's
    pub name: String,
    /// seconds
    pub elapsed: f32,
}

#[derive(Clone, Debug)]
struct Run {
    node: NodeId,
    slot: usize,
    item: AnimItem,
    kf: Rc<Keyframes>,
    props: Vec<Prop>,
    start: f64,
    /// a paused animation: how far it was when it stopped (ms)
    held: Option<f64>,
    started: bool,
    iter_seen: u32,
    ended: bool,
    /// the keyframes' styles for the base style they were made from
    cache: Option<(usize, Vec<Rc<ComputedStyle>>)>,
}

#[derive(Clone, Debug)]
struct Trans {
    node: NodeId,
    prop: Prop,
    from: Val,
    to: Val,
    start: f64,
    item: TransItem,
}

/// The animations and transitions of one page.
#[derive(Default)]
pub struct Animator {
    runs: Vec<Run>,
    trans: Vec<Trans>,
    /// the last style of elements that have transitions (a change is compared with it)
    seen: BTreeMap<NodeId, Rc<ComputedStyle>>,
    /// elements that had animated values at the last `styles_at` (and the properties): they go back to their own
    /// style when nothing moves them any more
    shown: BTreeMap<NodeId, u16>,
    pub events: Vec<Event>,
    /// every animation and transition at its end at once (`settest webanim off`, Settings > Animations Off)
    pub off: bool,
    /// what the last frame put on the boxes (taken off again by the next one)
    pub patches: Patches,
}

/// One element's animated values (`Animator::styles_at`): its style with them, which properties they are, and its
/// own style (what its children inherited from).
#[derive(Clone, Debug)]
pub struct Shown {
    pub node: NodeId,
    pub style: Rc<ComputedStyle>,
    pub base: Rc<ComputedStyle>,
    pub mask: u16,
}

impl Animator {
    pub fn new() -> Animator {
        Animator::default()
    }

    /// Nothing is running or held, and no box carries an animated value.
    pub fn idle(&self) -> bool {
        self.runs.is_empty() && self.trans.is_empty() && self.shown.is_empty() && self.patches.is_empty()
    }

    /// Something moves (the host asks for frames): a transition, or an animation that has not ended and is not
    /// paused.
    pub fn active(&self) -> bool {
        !self.off && (!self.trans.is_empty() || self.runs.iter().any(|r| !r.ended && r.held.is_none()))
    }

    /// The elements that move now (the host asks for frames only when one of them is in sight).
    pub fn moving(&self) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = self.trans.iter().map(|t| t.node).collect();
        out.extend(self.runs.iter().filter(|r| !r.ended && r.held.is_none()).map(|r| r.node));
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Follows a restyle: starts the CSS animations elements ask for now and stops the ones they no longer do; starts
    /// a transition for every transitioned property whose value changed since the last time.
    pub fn sync(&mut self, styles: &Styles, keyframes: &dyn Fn(&str) -> Option<Rc<Keyframes>>, now: f64) {
        // what the elements ask for: (node, slot, item, keyframes)
        let mut want: Vec<(NodeId, usize, AnimItem, Rc<Keyframes>)> = Vec::new();
        for (i, s) in styles.nodes.iter().enumerate() {
            let Some(s) = s else { continue };
            if s.display == Display::None {
                continue;
            }
            if let Some(a) = s.anim.as_deref() {
                for slot in 0..a.names.len() {
                    let item = a.item(slot);
                    if item.name.is_empty() {
                        continue;
                    }
                    if let Some(kf) = keyframes(&item.name) {
                        want.push((i as NodeId, slot, item, kf));
                    }
                }
            }
        }
        // keep the ones still asked for (with their new settings), start the new ones
        let mut kept: Vec<Run> = Vec::with_capacity(want.len());
        let mut old = core::mem::take(&mut self.runs);
        for (node, slot, item, kf) in want {
            match old.iter().position(|r| r.node == node && r.slot == slot && r.item.name == item.name) {
                Some(k) => {
                    let mut r = old.swap_remove(k);
                    // play-state: paused holds the time it got to; running again goes on from there
                    match (item.paused, r.held) {
                        (true, None) => r.held = Some(now - r.start),
                        (false, Some(h)) => {
                            r.start = now - h;
                            r.held = None;
                        }
                        _ => {}
                    }
                    if !Rc::ptr_eq(&r.kf, &kf) {
                        r.props = kf.props();
                        r.kf = kf;
                        r.cache = None;
                    }
                    if r.item.dur != item.dur || r.item.iter != item.iter {
                        r.ended = false;
                    }
                    r.item = item;
                    kept.push(r);
                }
                None => {
                    let props = kf.props();
                    let held = if item.paused { Some(0.0) } else { None };
                    kept.push(Run { node, slot, item, kf, props, start: now, held, started: false, iter_seen: 0, ended: false, cache: None });
                }
            }
        }
        self.runs = kept;
        // transitions
        for (i, s) in styles.nodes.iter().enumerate() {
            let node = i as NodeId;
            let Some(s) = s else {
                self.seen.remove(&node);
                continue;
            };
            let has = s.trans.is_some() && s.display != Display::None;
            if !has && !self.seen.contains_key(&node) {
                continue;
            }
            if let (Some(old), Some(t)) = (self.seen.get(&node).cloned(), s.trans.as_deref()) {
                if !Rc::ptr_eq(&old, s) && s.display != Display::None && old.display != Display::None {
                    for p in ALL_PROPS {
                        let Some(item) = t.for_prop(p) else { continue };
                        let (ov, nv) = (get(&old, p), get(s, p));
                        if ov == nv {
                            continue;
                        }
                        // from where it is shown now (a transition on its way turns round from there)
                        let from = match self.trans.iter().position(|x| x.node == node && x.prop == p) {
                            Some(k) => {
                                let x = self.trans.swap_remove(k);
                                trans_value(&x, now)
                            }
                            None => ov,
                        };
                        if from == nv {
                            continue;
                        }
                        self.trans.push(Trans { node, prop: p, from, to: nv, start: now, item });
                    }
                }
            }
            if has {
                self.seen.insert(node, s.clone());
            } else {
                self.seen.remove(&node);
            }
        }
        // a transition whose element no longer has a style (removed) or no longer transitions it
        self.trans.retain(|x| match styles.nodes.get(x.node as usize).and_then(|s| s.as_ref()) {
            Some(s) => s.display != Display::None && s.trans.as_deref().map(|t| t.for_prop(x.prop).is_some()).unwrap_or(false),
            None => false,
        });
    }

    /// The animated values at `now`: every element an animation or a transition shows now (and the ones that
    /// showed some at the last call and do not any more, with their own values back). Events go to `events`.
    pub fn styles_at(&mut self, doc: &Document, styles: &Styles, env: &MediaEnv, now: f64) -> Vec<Shown> {
        let mut cur: BTreeMap<NodeId, (ComputedStyle, Rc<ComputedStyle>, u16)> = BTreeMap::new();
        let off = self.off;
        // transitions first: animations go over them
        let mut done: Vec<usize> = Vec::new();
        for (k, x) in self.trans.iter().enumerate() {
            let Some(base) = styles.get(x.node) else { continue };
            let local = now - x.start - x.item.delay as f64;
            if off || local >= x.item.dur as f64 {
                done.push(k);
                self.events.push(Event { node: x.node, kind: "transitionend", name: String::from(prop_name(x.prop)), elapsed: x.item.dur / 1000.0 });
                continue;
            }
            let v = trans_value(x, now);
            let e = cur.entry(x.node).or_insert_with(|| ((**base).clone(), base.clone(), 0));
            set(&mut e.0, x.prop, &v);
            e.2 |= x.prop.bit();
        }
        for k in done.into_iter().rev() {
            self.trans.swap_remove(k);
        }
        // animations, in their order (a later one wins)
        let mut runs = core::mem::take(&mut self.runs);
        runs.sort_by_key(|r| (r.node, r.slot));
        for r in runs.iter_mut() {
            let Some(base) = styles.get(r.node).cloned() else { continue };
            let Some(p) = run_progress(r, now, off, &mut self.events) else { continue };
            // the keyframes' styles (made once per base style)
            let key = Rc::as_ptr(&base) as usize;
            if r.cache.as_ref().map(|c| c.0) != Some(key) {
                let parent = doc.parent_element(r.node);
                let ps = if parent != NONE { styles.get(parent).cloned() } else { None };
                let pst = ps.unwrap_or_else(|| Rc::new(ComputedStyle::initial()));
                let cx = crate::css::style::ApplyCtx { parent: &pst, root_font: styles.root_font, env, cq: (env.width, env.height) };
                let list: Vec<Rc<ComputedStyle>> = r
                    .kf
                    .frames
                    .iter()
                    .map(|f| {
                        let mut s = (*base).clone();
                        for d in f.decls.iter() {
                            s.apply(&d.name, &d.value, &cx);
                        }
                        Rc::new(s)
                    })
                    .collect();
                r.cache = Some((key, list));
            }
            let frames = &r.cache.as_ref().unwrap().1;
            let e = cur.entry(r.node).or_insert_with(|| ((*base).clone(), base.clone(), 0));
            for &prop in &r.props {
                // the keyframes that set this property, with "from" / "to" made of the element's own value
                let mut pts: Vec<(f32, Option<Timing>, Val)> = Vec::new();
                for (fi, f) in r.kf.frames.iter().enumerate() {
                    if f.decls.iter().any(|d| props_of(&d.name).contains(&prop)) {
                        pts.push((f.at, f.timing, get(&frames[fi], prop)));
                    }
                }
                if pts.is_empty() {
                    continue;
                }
                if pts[0].0 > 0.0 {
                    pts.insert(0, (0.0, None, get(&base, prop)));
                }
                if pts[pts.len() - 1].0 < 1.0 {
                    pts.push((1.0, None, get(&base, prop)));
                }
                let mut k = 0;
                while k + 1 < pts.len() && pts[k + 1].0 <= p && pts[k + 1].0 < 1.0 {
                    k += 1;
                }
                let v = if k + 1 >= pts.len() {
                    pts[k].2.clone()
                } else {
                    let (a, b) = (&pts[k], &pts[k + 1]);
                    let span = b.0 - a.0;
                    let local = if span > 0.0 { (p - a.0) / span } else { 1.0 };
                    let eased = a.1.unwrap_or(r.item.timing).at(local);
                    lerp(&a.2, &b.2, eased)
                };
                set(&mut e.0, prop, &v);
                e.2 |= prop.bit();
            }
        }
        // finished ones that do not hold their end go
        runs.retain(|r| !(r.ended && r.item.fill & 1 == 0));
        self.runs = runs;
        let mut out: Vec<Shown> = Vec::with_capacity(cur.len());
        let mut shown: BTreeMap<NodeId, u16> = BTreeMap::new();
        for (node, (s, base, mask)) in cur {
            shown.insert(node, mask);
            out.push(Shown { node, style: Rc::new(s), base, mask });
        }
        // elements that showed animated values and do not any more: their own values back
        for (&node, &mask) in self.shown.iter() {
            if !shown.contains_key(&node) {
                if let Some(base) = styles.get(node) {
                    out.push(Shown { node, style: base.clone(), base: base.clone(), mask });
                }
            }
        }
        self.shown = shown;
        out
    }
}

fn prop_name(p: Prop) -> &'static str {
    match p {
        Prop::Opacity => "opacity",
        Prop::Color => "color",
        Prop::Background => "background-color",
        Prop::BorderColor => "border-color",
        Prop::OutlineColor => "outline-color",
        Prop::Transform => "transform",
        Prop::Filter => "filter",
        Prop::Shadow => "box-shadow",
        Prop::Visibility => "visibility",
    }
}

fn trans_value(x: &Trans, now: f64) -> Val {
    let local = now - x.start - x.item.delay as f64;
    if local <= 0.0 {
        return x.from.clone();
    }
    if local >= x.item.dur as f64 {
        return x.to.clone();
    }
    let t = x.item.timing.at((local / x.item.dur as f64) as f32);
    lerp(&x.from, &x.to, t)
}

/// Where in its keyframes an animation is at `now` (0..1), None = it shows nothing now (before its delay without
/// `backwards`, after its end without `forwards`). Its events go to `ev`.
fn run_progress(r: &mut Run, now: f64, off: bool, ev: &mut Vec<Event>) -> Option<f32> {
    let it = &r.item;
    let dur = it.dur as f64;
    let iters = it.iter as f64;
    let active = if it.iter == f32::INFINITY { f64::INFINITY } else { dur * iters };
    let elapsed = match r.held {
        Some(h) => h,
        None => now - r.start,
    };
    let local = if off { if active.is_finite() { it.delay as f64 + active } else { it.delay as f64 } } else { elapsed } - it.delay as f64;
    // where in an iteration, by direction
    let dir_p = |iter: f64, p: f64| -> f32 {
        let odd = (iter as u64) % 2 == 1;
        let rev = match it.dir {
            1 => true,
            2 => odd,
            3 => !odd,
            _ => false,
        };
        let p = if rev { 1.0 - p } else { p };
        p as f32
    };
    if local < 0.0 {
        return if it.fill & 2 != 0 { Some(dir_p(0.0, 0.0)) } else { None };
    }
    if !r.started {
        r.started = true;
        ev.push(Event { node: r.node, kind: "animationstart", name: it.name.clone(), elapsed: 0.0 });
    }
    if local >= active || dur <= 0.0 {
        if !r.ended {
            r.ended = true;
            ev.push(Event { node: r.node, kind: "animationend", name: it.name.clone(), elapsed: (active as f32) / 1000.0 });
        }
        if it.fill & 1 == 0 {
            return None;
        }
        // the end of the last iteration
        let (iter, p) = if dur <= 0.0 || !active.is_finite() {
            (0.0, 0.0)
        } else {
            let whole = floorf(it.iter) as f64;
            let frac = iters - whole;
            if frac > 0.0 {
                (whole, frac)
            } else {
                (fmax(0.0, (whole - 1.0) as f32) as f64, 1.0)
            }
        };
        return Some(dir_p(iter, p));
    }
    let iter = floorf((local / dur) as f32) as f64;
    let p = (local - iter * dur) / dur;
    if (iter as u32) > r.iter_seen {
        r.iter_seen = iter as u32;
        ev.push(Event { node: r.node, kind: "animationiteration", name: it.name.clone(), elapsed: (local as f32) / 1000.0 });
    }
    Some(dir_p(iter, p))
}

// ---------------------------------------------------------------- onto the boxes

/// The boxes the last `apply_to_boxes` changed: (box, the style it put there, the box's own style).
#[derive(Clone, Default, Debug)]
pub struct Patches {
    /// (box, the style put there, the box's own style, the properties put there)
    list: Vec<(BoxId, Rc<ComputedStyle>, Rc<ComputedStyle>, u16)>,
    /// See `layer_boxes`.
    layers: Option<Vec<BoxId>>,
}

impl Patches {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// After `apply_to_boxes`: Some = this frame differs from the last one only in how these boxes are turned,
    /// scaled, moved through a matrix or faded as a group, so the display list need not be built again -
    /// `layout::paint::patch_layers` puts their layers into the list as it is (web-speed-4 F2.1). None = build
    /// the list again (the first frame, a colour / shadow / filter moves, an animation started or ended, a plain
    /// `translate` moved its box's items, an opacity that is not a group's).
    pub fn layer_boxes(&self) -> Option<&[BoxId]> {
        self.layers.as_deref()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.layers = None;
    }
}

/// What a box gets from an animated ancestor whose values its style took over (`color`, `visibility`).
#[derive(Clone, Copy)]
struct Carry {
    base_color: Color,
    color: Color,
    base_vis: bool,
    vis: bool,
    mask: u16,
}

fn patched(st: &Rc<ComputedStyle>, from: &ComputedStyle, mask: u16) -> Rc<ComputedStyle> {
    let mut s = (**st).clone();
    for p in ALL_PROPS {
        if mask & p.bit() != 0 {
            set(&mut s, p, &get(from, p));
        }
    }
    s.animated = true;
    Rc::new(s)
}

/// Puts animated values on the boxes of the last layout (the host then builds a new display list, no layout): an
/// element's own boxes, its text, its anonymous boxes, and the children that inherited its colour or visibility.
pub fn apply_to_boxes(lr: &mut LayoutResult, doc: &Document, shown: &[Shown], patches: &mut Patches) -> bool {
    // the last frame's values come off first (the boxes are the same while the style there is still ours; a new
    // layout built them again from the page's own styles): every frame starts from the boxes' own styles
    let mut changed = false;
    patches.layers = None;
    // the last frame's records, to tell what this frame changes (`Patches::layer_boxes`); `whole` = every one of
    // them was still on its box
    let mut whole = true;
    let mut last: Vec<(BoxId, Rc<ComputedStyle>, Rc<ComputedStyle>, u16)> = Vec::with_capacity(patches.list.len());
    for (b, ours, base, mask) in patches.list.drain(..) {
        if b < lr.boxes.len() && Rc::ptr_eq(&lr.boxes[b].style, &ours) {
            lr.boxes[b].style = base.clone();
            changed = true;
        } else {
            whole = false;
        }
        last.push((b, ours, base, mask));
    }
    if shown.is_empty() || lr.boxes.is_empty() || lr.root >= lr.boxes.len() {
        return changed;
    }
    let map: BTreeMap<NodeId, &Shown> = shown.iter().map(|s| (s.node, s)).collect();
    let mut stack: Vec<(BoxId, Option<Carry>)> = alloc::vec![(lr.root, None)];
    let mut guard = 0usize;
    while let Some((b, carry)) = stack.pop() {
        guard += 1;
        if guard > 4_000_000 {
            break;
        }
        let node = lr.boxes[b].node;
        let is_el = node != NONE && doc.node(node).is_element();
        let own: Option<&Shown> = if is_el {
            map.get(&node).copied()
        } else if node != NONE {
            // text: its element's values
            let p = doc.node(node).parent;
            if p != NONE {
                map.get(&p).copied()
            } else {
                None
            }
        } else {
            None
        };
        let mut next = carry;
        if let Some(sh) = own {
            let st = lr.boxes[b].style.clone();
            let mask = if is_el { sh.mask } else { sh.mask & (Prop::Color.bit() | Prop::Visibility.bit()) };
            let ours = patched(&st, &sh.style, mask);
            patches.list.push((b, ours.clone(), st, mask));
            lr.boxes[b].style = ours;
            changed = true;
            if is_el {
                next = Some(Carry { base_color: sh.base.color, color: sh.style.color, base_vis: sh.base.visible, vis: sh.style.visible, mask: sh.mask & (Prop::Color.bit() | Prop::Visibility.bit()) });
            }
        } else if let Some(c) = carry {
            // took the animated element's value over: its colour / visibility follows
            let st = lr.boxes[b].style.clone();
            let mut m = 0u16;
            if c.mask & Prop::Color.bit() != 0 && st.color == c.base_color {
                m |= Prop::Color.bit();
            }
            if c.mask & Prop::Visibility.bit() != 0 && st.visible == c.base_vis {
                m |= Prop::Visibility.bit();
            }
            if m != 0 {
                let mut s = (*st).clone();
                if m & Prop::Color.bit() != 0 {
                    s.color = c.color;
                }
                if m & Prop::Visibility.bit() != 0 {
                    s.visible = c.vis;
                }
                let ours = Rc::new(s);
                patches.list.push((b, ours.clone(), st, m));
                lr.boxes[b].style = ours;
                changed = true;
            }
            next = if m != 0 { Some(Carry { mask: m, ..c }) } else { None };
        }
        for &k in lr.boxes[b].children.iter() {
            stack.push((k, next));
        }
    }
    // F2.1: the same boxes carry the same properties as in the last frame, and those are only the transform and
    // the opacity, with nothing that moves or re-colours an item: only layers change
    let only = Prop::Transform.bit() | Prop::Opacity.bit();
    let group = |o: f32| o > 0.01 && o < 0.996;
    if whole && !last.is_empty() && last.len() == patches.list.len() {
        let same = last.iter().zip(patches.list.iter()).all(|(a, n)| {
            let (w, h) = (lr.boxes[n.0].w, lr.boxes[n.0].h);
            a.0 == n.0
                && a.3 == n.3
                && n.3 & !only == 0
                && Rc::ptr_eq(&a.2, &n.2)
                && crate::layout::paint::translate_shift(&a.1, w, h) == crate::layout::paint::translate_shift(&n.1, w, h)
                && (a.1.opacity == n.1.opacity || (group(a.1.opacity) && group(n.1.opacity)))
        });
        if same {
            patches.layers = Some(patches.list.iter().map(|n| n.0).collect());
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::tokenizer::tokenize;

    #[test]
    fn timing_functions() {
        let e = Timing::parse(&tokenize("ease")).unwrap();
        assert!(fabs(e.at(0.5) - 0.8024) < 0.002, "ease(0.5) = {}", e.at(0.5));
        assert_eq!(Timing::parse(&tokenize("linear")).unwrap().at(0.3), 0.3);
        let s = Timing::parse(&tokenize("steps(4)")).unwrap();
        assert_eq!((s.at(0.0), s.at(0.3), s.at(0.99), s.at(1.0)), (0.0, 0.25, 0.75, 1.0));
        let s = Timing::parse(&tokenize("steps(4, start)")).unwrap();
        assert_eq!((s.at(0.0), s.at(0.3)), (0.25, 0.5));
        let b = Timing::parse(&tokenize("cubic-bezier(0.68, -0.55, 0.27, 1.55)")).unwrap();
        assert!(b.at(0.9) > 1.0, "back-out overshoots");
    }

    #[test]
    fn shorthands() {
        let a = AnimLists::parse_shorthand(&tokenize("spin 2s linear infinite, fade .5s ease-out 1s both")).unwrap();
        assert_eq!(a.names, ["spin", "fade"]);
        let (x, y) = (a.item(0), a.item(1));
        assert_eq!((x.dur, x.iter, x.timing), (2000.0, f32::INFINITY, Timing::Linear));
        assert_eq!((y.dur, y.delay, y.fill), (500.0, 1000.0, 3));
        let t = TransLists::parse_shorthand(&tokenize("opacity .3s, transform 200ms cubic-bezier(.2,.8,.2,1) 50ms")).unwrap();
        assert_eq!(t.for_prop(Prop::Opacity).unwrap().dur, 300.0);
        assert_eq!(t.for_prop(Prop::Transform).unwrap().delay, 50.0);
        assert!(t.for_prop(Prop::Color).is_none());
        let all = TransLists::parse_shorthand(&tokenize("all .2s")).unwrap();
        assert!(all.for_prop(Prop::Background).is_some());
        let mut l = AnimLists::default();
        assert!(l.set_longhand("animation-name", &tokenize("a, b")));
        assert!(l.set_longhand("animation-duration", &tokenize("1s")));
        assert_eq!(l.item(1).dur, 1000.0);
    }

    /// A page: a fade-in that holds its end, a transition started by a class, a spinner, events, the boxes.
    /// F2.1: frame after frame, the display list that only had its layers patched (`Patches::layer_boxes` +
    /// `patch_layers`) must be the list a whole rebuild makes. Returns (frames, frames that were patched).
    fn patched_equals_rebuilt(html: &str, css: &str, step_ms: f64, until_ms: f64) -> (u32, u32) {
        use crate::css::style::Cascade;
        use crate::css::{parse_stylesheet, Origin, RuleIndex};
        use crate::layout::{layout, paint::patch_layers, relist, MonoMeasure, NoImages, Viewport};
        let env = MediaEnv { width: 800.0, height: 600.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        let doc = crate::html::parse(html);
        let styles = Cascade { index: &idx, env, state: crate::css::selectors::State::none(), base: "" }.compute(&doc);
        let kf = |n: &str| idx.keyframes.get(n).cloned();
        let vp = Viewport { width: 800.0, height: 600.0 };
        let (mut a, mut b) = (Animator::new(), Animator::new());
        a.sync(&styles, &kf, 0.0);
        b.sync(&styles, &kf, 0.0);
        let mut fast = Some(layout(&doc, &styles, &MonoMeasure, &NoImages, vp));
        let mut full = Some(layout(&doc, &styles, &MonoMeasure, &NoImages, vp));
        let (mut pa, mut pb) = (Patches::default(), Patches::default());
        let (mut frames, mut patched_n) = (0u32, 0u32);
        let mut now = 0.0;
        while now <= until_ms {
            let shown = a.styles_at(&doc, &styles, &env, now);
            let mut lr = fast.take().unwrap();
            apply_to_boxes(&mut lr, &doc, &shown, &mut pa);
            let boxes: Option<Vec<BoxId>> = pa.layer_boxes().map(|l| l.to_vec());
            let done = match boxes {
                Some(l) => patch_layers(&mut lr, &l),
                None => false,
            };
            if done {
                patched_n += 1;
            } else {
                lr = relist(lr, &doc, &styles, &MonoMeasure, &NoImages, vp);
            }
            let shown = b.styles_at(&doc, &styles, &env, now);
            let mut lf = full.take().unwrap();
            apply_to_boxes(&mut lf, &doc, &shown, &mut pb);
            lf = relist(lf, &doc, &styles, &MonoMeasure, &NoImages, vp);
            let (x, y) = (alloc::format!("{:?}", lr.list.items), alloc::format!("{:?}", lf.list.items));
            assert!(x == y, "frame at {} ms (patched: {}): the lists differ\n patched: {}\n rebuilt: {}", now, done, x, y);
            assert_eq!(alloc::format!("{:?}", lr.list.fixed), alloc::format!("{:?}", lf.list.fixed), "fixed items at {} ms", now);
            frames += 1;
            fast = Some(lr);
            full = Some(lf);
            now += step_ms;
        }
        (frames, patched_n)
    }

    #[test]
    fn layer_patches_equal_a_rebuilt_list() {
        const CSS: &str = "@keyframes spin { to { transform: rotate(360deg) } }\
            @keyframes pulse { from { opacity: 0.3; transform: scale(0.8) } to { opacity: 0.9; transform: scale(1.2) rotate(10deg) } }\
            @keyframes slide { from { transform: translateX(0) } to { transform: translateX(80px) } }\
            @keyframes blink { from { color: rgb(0, 0, 0) } to { color: rgb(200, 0, 0) } }\
            @keyframes show { from { opacity: 0 } to { opacity: 1 } }\
            .spin { width: 40px; height: 40px; background: red; animation: spin 1s linear infinite }\
            .pulse { width: 120px; background: #eef; animation: pulse 700ms ease-in-out infinite alternate }\
            .fix { position: fixed; top: 10px; right: 10px; width: 30px; height: 30px; background: blue; animation: spin 2s linear infinite }\
            .slide { animation: slide 1s linear infinite alternate } .blink { animation: blink 500ms linear infinite alternate }\
            .show { animation: show 600ms linear 200ms both } .half { opacity: 0.5 } .turned { transform: rotate(5deg) }";
        // spinners, a pulsing card with text in it, one in a fixed box: nearly every frame is a patch (not the
        // first one, and not the ones where a matrix is the identity or an opacity leaves the group range)
        let (frames, patched) = patched_equals_rebuilt(
            "<p>before</p><div class=spin></div><div class=pulse>a card <b>with</b> words in it<div class=spin></div></div><div class=fix></div><p>after</p>",
            CSS, 37.0, 4000.0);
        assert!(patched * 10 >= frames * 8, "{} of {} frames patched", patched, frames);
        // a fade in from 0 to 1: patched in between, rebuilt at the ends (no group opacity there)
        let (frames, patched) = patched_equals_rebuilt("<div class=show>fading <i>in</i></div><p>text</p>", CSS, 23.0, 1200.0);
        assert!(patched > 5 && patched < frames, "{} of {} frames patched", patched, frames);
        // a plain translate moves the box's own items, a colour repaints them: never a patch
        let (_, patched) = patched_equals_rebuilt("<div class=slide>slides</div><div class=spin></div>", CSS, 37.0, 2500.0);
        assert_eq!(patched, 0, "a plain translate is built again");
        let (_, patched) = patched_equals_rebuilt("<div class=blink>blinks</div><div class=spin></div>", CSS, 37.0, 1500.0);
        assert_eq!(patched, 0, "a colour is built again");
        // a spinner inside another layer (a faded parent, a turned parent): that layer is placed again around it
        let (frames, patched) = patched_equals_rebuilt("<div class=half>half <div class=spin></div></div>", CSS, 37.0, 1500.0);
        assert!(patched * 10 >= frames * 8, "inside a group opacity: {} of {} frames patched", patched, frames);
        let (frames, patched) = patched_equals_rebuilt("<div class=turned>turned <div class=spin></div></div>", CSS, 37.0, 1500.0);
        assert!(patched * 10 >= frames * 8, "inside a turned box: {} of {} frames patched", patched, frames);
    }

    #[test]
    fn animator_on_a_page() {
        use crate::css::style::Cascade;
        use crate::css::{parse_stylesheet, Origin, RuleIndex};
        let html = "<div id=f>fade</div><div id=t class=a>t <span id=in>inner</span></div><div id=s>s</div>";
        let css = "@keyframes fade { from { opacity: 0; transform: translateY(20px) } to { opacity: 1 } }\
                   @keyframes spin { to { transform: rotate(360deg) } }\
                   #f { opacity: 0; animation: fade 1s linear 0.5s forwards }\
                   #t { color: rgb(0, 0, 0); transition: color 1s linear } #t.b { color: rgb(200, 0, 0) }\
                   #s { animation: spin 2s linear infinite }";
        let env = MediaEnv { width: 800.0, height: 600.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        assert!(idx.keyframes.contains_key("fade") && idx.keyframes.contains_key("spin"));
        let mut doc = crate::html::parse(html);
        let styles = Cascade { index: &idx, env, state: crate::css::selectors::State::none(), base: "" }.compute(&doc);
        let kf = |n: &str| idx.keyframes.get(n).cloned();
        let mut a = Animator::new();
        a.sync(&styles, &kf, 0.0);
        let (f, t, s, inner) = (doc.get_element_by_id("f"), doc.get_element_by_id("t"), doc.get_element_by_id("s"), doc.get_element_by_id("in"));
        let at = |a: &mut Animator, doc: &Document, styles: &Styles, now: f64, n: NodeId| -> Option<Rc<ComputedStyle>> { a.styles_at(doc, styles, &env, now).into_iter().find(|x| x.node == n).map(|x| x.style) };
        // before the delay: no `backwards`, its own opacity (0) shows; halfway: 0.5 and 10 px down; after: holds 1
        assert!(at(&mut a, &doc, &styles, 100.0, f).is_none());
        let mid = at(&mut a, &doc, &styles, 1000.0, f).unwrap();
        assert!(fabs(mid.opacity - 0.5) < 0.01, "opacity {}", mid.opacity);
        assert!(fabs(mid.translate[1].0 - 10.0) < 0.1, "translate {:?}", mid.translate);
        let end = at(&mut a, &doc, &styles, 5000.0, f).unwrap();
        assert_eq!(end.opacity, 1.0);
        assert!(a.events.iter().any(|e| e.node == f && e.kind == "animationend"));
        // the spinner never ends
        let sp = at(&mut a, &doc, &styles, 5500.0, s).unwrap();
        let rot = sp.fx.as_ref().and_then(|e| e.transform.first().copied());
        assert!(matches!(rot, Some(TransformFn::Rotate(d)) if fabs(d - 270.0) < 0.5), "{:?}", rot);
        assert!(a.active());
        // a class change starts the colour transition from where it is
        doc.set_attr(t, "class", "a b");
        let styles2 = Cascade { index: &idx, env, state: crate::css::selectors::State::none(), base: "" }.compute(&doc);
        a.sync(&styles2, &kf, 6000.0);
        let shown = a.styles_at(&doc, &styles2, &env, 6500.0);
        let tt = shown.iter().find(|x| x.node == t).unwrap();
        assert_eq!(tt.style.color, Color { r: 100, g: 0, b: 0, a: 255 });
        // onto the boxes: the element and the child that inherited its colour
        let mut lr = crate::layout::layout(&doc, &styles2, &crate::layout::MonoMeasure, &crate::layout::NoImages, crate::layout::Viewport { width: 800.0, height: 600.0 });
        let mut patches = Patches::default();
        assert!(apply_to_boxes(&mut lr, &doc, &shown, &mut patches));
        let col = |lr: &LayoutResult, n: NodeId| lr.boxes.iter().find(|b| b.node == n).map(|b| b.style.color);
        assert_eq!(col(&lr, t), Some(Color { r: 100, g: 0, b: 0, a: 255 }));
        assert_eq!(col(&lr, inner), Some(Color { r: 100, g: 0, b: 0, a: 255 }));
        // the next frame on the same boxes: the child still follows (each frame starts from the boxes' own styles)
        let shown = a.styles_at(&doc, &styles2, &env, 6750.0);
        assert!(apply_to_boxes(&mut lr, &doc, &shown, &mut patches));
        assert_eq!(col(&lr, t), Some(Color { r: 150, g: 0, b: 0, a: 255 }));
        assert_eq!(col(&lr, inner), Some(Color { r: 150, g: 0, b: 0, a: 255 }));
        // done: the transition ends with an event and the element's own colour; nothing animated is left on the boxes
        let shown = a.styles_at(&doc, &styles2, &env, 8000.0);
        assert!(a.events.iter().any(|e| e.node == t && e.kind == "transitionend" && e.name == "color"));
        let base = styles2.get(t).unwrap().color;
        apply_to_boxes(&mut lr, &doc, &shown.into_iter().filter(|x| x.node != t).collect::<Vec<_>>(), &mut patches);
        assert_eq!(col(&lr, t), Some(base));
        assert_eq!(col(&lr, inner), Some(base));
        // a new layout (boxes built again): the old frame's records are dropped, nothing is put back on them
        let mut lr2 = crate::layout::layout(&doc, &styles2, &crate::layout::MonoMeasure, &crate::layout::NoImages, crate::layout::Viewport { width: 800.0, height: 600.0 });
        let before: Vec<*const ComputedStyle> = lr2.boxes.iter().map(|b| Rc::as_ptr(&b.style)).collect();
        apply_to_boxes(&mut lr2, &doc, &[], &mut patches);
        assert!(patches.is_empty());
        assert!(lr2.boxes.iter().zip(before.iter()).all(|(b, &p)| Rc::as_ptr(&b.style) == p));
        // everything at its end at once
        let mut b = Animator::new();
        b.off = true;
        b.sync(&styles, &kf, 0.0);
        let e = b.styles_at(&doc, &styles, &env, 0.0).into_iter().find(|x| x.node == f).unwrap();
        assert_eq!(e.style.opacity, 1.0);
    }

    #[test]
    fn values_between() {
        let a = Val::C(Color { r: 255, g: 0, b: 0, a: 255 });
        let b = Val::C(Color { r: 0, g: 0, b: 255, a: 0 });
        // premultiplied: a fading red stays red
        assert_eq!(lerp(&a, &b, 0.5), Val::C(Color { r: 255, g: 0, b: 0, a: 128 }));
        let t0 = Val::T(Vec::new());
        let t1 = Val::T(alloc::vec![TransformFn::Translate(Len::ZERO, Len::Val(20.0, 0.0)), TransformFn::Scale(0.5, 0.5)]);
        assert_eq!(lerp(&t0, &t1, 0.5), Val::T(alloc::vec![TransformFn::Translate(Len::ZERO, Len::Val(10.0, 0.0)), TransformFn::Scale(0.75, 0.75)]));
        assert_eq!(lerp(&Val::B(false), &Val::B(true), 0.1), Val::B(true));
    }
}
