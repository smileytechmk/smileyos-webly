//! Selection uses the same text, font advances and document coordinates as painting.
//! Rebuild after reflow, never on scroll. No clipboard or window dependencies.
use crate::find;
use alloc::{string::String, sync::Arc, vec, vec::Vec};
use smiley_web::{
    css::style::Styles,
    dom::{Document, NodeId, NONE},
    layout::paint::Item,
    paint::{host, Weight},
};

type Pos = (usize, usize); // run and UTF-8 byte offset
type Rect = [i32; 4];

struct Run {
    text: Arc<str>,
    order: usize,
    block: NodeId,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    link: NodeId,
    size4: usize,
    face: u32,
    bold: bool,
    spacing: i16,
    sub: u8,
    clip: Rect, // left, top, right, bottom
}

impl Run {
    fn visible(&self, left: i32, right: i32, scroll: i32, height: i32) -> Option<Rect> {
        let x = left.max(self.clip[0]);
        let y = self.y.max(self.clip[1]).max(scroll);
        let end = right.min(self.clip[2]);
        let bottom = self
            .y
            .saturating_add(self.h)
            .min(self.clip[3])
            .min(scroll.saturating_add(height));
        (x < end && y < bottom).then(|| [x, y - scroll, end - x, bottom - y])
    }

    fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }

    fn same_line(&self, other: &Self) -> bool {
        self.block == other.block && self.y.abs_diff(other.y) <= (self.h.min(other.h) / 2) as u32
    }

    fn offset(&self, byte: usize) -> i32 {
        if byte == 0 {
            return self.x;
        }
        if byte == self.text.len() {
            return self.right();
        }
        let weight = if self.bold {
            Weight::Bold
        } else {
            Weight::Regular
        };
        let prefix = &self.text[..byte];
        let width = (host().measure_face_w256)(prefix.as_bytes(), self.size4, self.face, weight)
            + prefix.chars().count() as i64 * self.spacing as i64 * 16
            + self.sub as i64 * 4;
        self.x
            .saturating_add(((width + 128) >> 8).clamp(0, self.w as i64) as i32)
    }

    fn caret(&self, x: i32) -> usize {
        if x <= self.x {
            return 0;
        }
        if x >= self.right() {
            return self.text.len();
        }
        let mut lo = 0;
        let mut hi = self.text.len();
        while lo < hi {
            let mut m = (lo + hi) / 2;
            while !self.text.is_char_boundary(m) {
                m -= 1;
            }
            let next = m + self.text[m..].chars().next().unwrap().len_utf8();
            if 2 * (x as i64) < self.offset(m) as i64 + self.offset(next) as i64 {
                hi = m;
            } else {
                lo = next;
            }
        }
        lo
    }
}

#[derive(Default)]
pub struct TextMap {
    runs: Vec<Run>,
    range: Option<(Pos, Pos)>,
}

impl TextMap {
    pub fn new(items: &[Item], width: i32, doc: &Document, styles: &Styles) -> Self {
        // A floating sidebar can be painted between lines of the article.
        // Traverse in DOM order, preserving the order of wraps within each node.
        let mut order = vec![(0, NONE); doc.node_count()];
        for (index, node) in doc.descendants(doc.root).enumerate() {
            let parent = doc.node(node).parent;
            let block = if styles
                .nodes
                .get(node as usize)
                .and_then(Option::as_ref)
                .is_some_and(|s| !s.display.is_inline_level())
            {
                node
            } else {
                order.get(parent as usize).map_or(NONE, |p| p.1)
            };
            order[node as usize] = (index, block);
        }
        let mut clips = vec![[0, 0, width, i32::MAX]];
        let mut runs = Vec::new();
        let mut pinned = false;
        for item in items {
            let clip = *clips.last().unwrap();
            match item {
                Item::PinStart => pinned = true,
                Item::PinEnd => pinned = false,
                Item::PushClip { x, y, w, h } => clips.push([
                    clip[0].max(*x),
                    clip[1].max(*y),
                    clip[2].min(x.saturating_add(*w)),
                    clip[3].min(y.saturating_add(*h)),
                ]),
                Item::PopClip if clips.len() > 1 => {
                    clips.pop();
                }
                Item::Text {
                    x,
                    y,
                    w,
                    text,
                    link,
                    node,
                    px,
                    bold,
                    color,
                    fx,
                    ..
                } if !pinned
                    && !find::is_mark(item)
                    && color.a > 0
                    && !text.is_empty()
                    && *w > 0 =>
                {
                    let Some(&(index, block)) = order.get(*node as usize) else {
                        continue;
                    };
                    let run = Run {
                        order: index,
                        block,
                        text: text.clone(),
                        x: *x,
                        y: *y,
                        w: *w,
                        h: i32::from(*px) * 5 / 4,
                        link: *link,
                        bold: *bold,
                        face: fx.face,
                        sub: fx.sub,
                        spacing: fx.spacing,
                        clip,
                        size4: if fx.size4 == 0 {
                            *px as usize * 4
                        } else {
                            fx.size4 as usize
                        },
                    };
                    if run.visible(*x, run.right(), 0, i32::MAX).is_some() {
                        runs.push(run);
                    }
                }
                _ => {}
            }
        }
        runs.sort_by_key(|r| r.order);
        Self { runs, range: None }
    }

    pub fn visible(&self, scroll: i32, height: i32) -> impl Iterator<Item = (Rect, NodeId)> + '_ {
        self.runs
            .iter()
            .filter_map(move |r| Some((r.visible(r.x, r.right(), scroll, height)?, r.link)))
    }

    /// Is a word under the pointer? Avoid selecting unrelated content from
    /// another row on a long press in the page margins.
    pub fn contains_text(&self, x: i32, y: i32) -> bool {
        self.runs.iter().any(|r| {
            let Some([left, top, w, h]) = r.visible(r.x, r.right(), 0, i32::MAX) else {
                return false;
            };
            x >= left && x < left + w && y >= top && y < top + h
        })
    }

    fn nearest(&self, x: i32, y: i32) -> Pos {
        let (index, run) = self
            .runs
            .iter()
            .enumerate()
            .min_by_key(|(_, r)| {
                let dx = x.abs_diff(x.clamp(r.x.max(r.clip[0]), r.right().min(r.clip[2])));
                let dy =
                    y.abs_diff(y.clamp(r.y.max(r.clip[1]), r.y.saturating_add(r.h).min(r.clip[3])));
                // Prefer the same row when dragging past the last letter.
                (u64::from(dy) * 12 + u64::from(dx), dy)
            })
            .unwrap();
        (index, run.caret(x))
    }

    /// Keep the selection tied to its text nodes as line breaks change.
    /// Whitespace at a soft wrap may be missing from the painted runs.
    pub fn restore_from(&mut self, old: &Self) {
        let Some((a, b)) = old.range else { return };
        let resolve = |(i, offset): Pos, end: bool| -> Option<Pos> {
            let order = old.runs[i].order;
            let begin = old.runs.partition_point(|r| r.order < order);
            let nonspace = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
            let mut remaining = old.runs[begin..i]
                .iter()
                .map(|r| nonspace(&r.text))
                .sum::<usize>()
                + nonspace(&old.runs[i].text[..offset]);
            let mut last = None;
            for (j, r) in self
                .runs
                .iter()
                .enumerate()
                .skip(self.runs.partition_point(|r| r.order < order))
            {
                if r.order != order {
                    break;
                }
                for (byte, c) in r.text.char_indices().filter(|(_, c)| !c.is_whitespace()) {
                    if remaining == 0 {
                        return Some((j, byte));
                    }
                    remaining -= 1;
                    if remaining == 0 && end {
                        return Some((j, byte + c.len_utf8()));
                    }
                }
                last = Some((j, r.text.len()));
            }
            last.filter(|_| remaining == 0)
        };
        if let (Some(start), Some(end)) = (resolve(a, false), resolve(b, true)) {
            self.range = (start < end).then_some((start, end));
        }
    }

    pub fn clear(&mut self) {
        self.range = None;
    }
    pub fn has_selection(&self) -> bool {
        self.range.is_some()
    }

    pub fn select_all(&mut self) {
        if let Some(end) = self.runs.last() {
            self.range = Some(((0, 0), (self.runs.len() - 1, end.text.len())));
        }
    }

    /// Both endpoints are in document coordinates, even across scrolls.
    pub fn select(&mut self, start: (i32, i32), end: (i32, i32), clicks: u32) {
        if self.runs.is_empty() {
            return;
        }
        let a = self.nearest(start.0, start.1);
        let b = self.nearest(end.0, end.1);
        let (mut a, mut b) = (a.min(b), a.max(b));
        if clicks >= 3 {
            while a.0 > 0 && self.runs[a.0].same_line(&self.runs[a.0 - 1]) {
                a.0 -= 1;
            }
            while b.0 + 1 < self.runs.len() && self.runs[b.0].same_line(&self.runs[b.0 + 1]) {
                b.0 += 1;
            }
            a.1 = 0;
            b.1 = self.runs[b.0].text.len();
        } else if clicks == 2 {
            let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'' || c == '’';
            a.1 = self.runs[a.0].text[..a.1].trim_end_matches(word).len();
            let s = &self.runs[b.0].text;
            b.1 = s.len() - s[b.1..].trim_start_matches(word).len();
        }
        self.range = (a < b).then_some((a, b));
    }

    fn pieces(&self) -> impl Iterator<Item = (&Run, usize, usize)> {
        self.range.into_iter().flat_map(move |(a, b)| {
            (a.0..=b.0).filter_map(move |i| {
                let r = &self.runs[i];
                let left = if i == a.0 { a.1 } else { 0 };
                let right = if i == b.0 { b.1 } else { r.text.len() };
                (left < right).then_some((r, left, right))
            })
        })
    }

    pub fn highlights(&self, scroll: i32, height: i32) -> impl Iterator<Item = Rect> + '_ {
        self.pieces()
            .filter_map(move |(r, a, b)| r.visible(r.offset(a), r.offset(b), scroll, height))
    }

    pub fn copy(&self, limit: usize) -> Option<String> {
        let mut text = String::new();
        let mut last: Option<&Run> = None;
        for (run, start, end) in self.pieces() {
            let part = &run.text[start..end];
            if let Some(prev) = last {
                let wrapped = !prev.same_line(run);
                if prev.block != run.block {
                    text.push('\n');
                } else if (wrapped || run.x > prev.right().saturating_add(1))
                    && !text.ends_with(char::is_whitespace)
                    && !part.starts_with(char::is_whitespace)
                {
                    text.push(' ');
                }
            }
            if text.len() + part.len() > limit {
                return None;
            }
            text.push_str(part);
            last = Some(run);
        }
        Some(text)
    }
}

// Native hosts can retain selection in the display list so that partial
// scroll paints and the fixed layer use the same coordinates as normal text.
const SELECTION_TAG: i32 = -7332;
pub fn strip_highlights(items: &mut Vec<Item>) {
    items.retain(|it| {
        !matches!(
            it,
            Item::Rect {
                radius: SELECTION_TAG,
                ..
            }
        )
    });
}
impl TextMap {
    pub fn paint_highlights(&self, items: &mut Vec<Item>) {
        use smiley_web::css::values::Color;
        strip_highlights(items);
        items.extend(self.highlights(0, i32::MAX).map(|[x, y, w, h]| Item::Rect {
            x,
            y,
            w,
            h,
            radius: SELECTION_TAG,
            color: Color {
                r: 55,
                g: 143,
                b: 255,
                a: 92,
            },
        }));
    }
}
