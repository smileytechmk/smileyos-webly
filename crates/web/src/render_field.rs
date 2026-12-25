//! The text inside a field: rows, scrolling to the caret, and the way between a point and a
//! place in the text. Painting and the host's editing share it, so the caret is drawn where
//! the next letter goes.

use super::*;
use crate::layout::paint::{Item, WidgetLook};

/// Rows of the text (byte ranges), the first one shown, and how far a single line is scrolled.
pub(super) struct Rows {
    pub rows: Vec<(usize, usize)>,
    pub top: usize,
    pub shift: i32,
}

pub(super) fn line_height(px: u16) -> i32 {
    (px as i32 * 6) / 5
}

fn first_top(look: &WidgetLook, px: u16) -> i32 {
    look.base as i32 - (px.max(1) as i32 * 4) / 5
}

fn width(s: &str, px: u16, look: &WidgetLook) -> i32 {
    if s.is_empty() {
        0
    } else {
        run_width(s, px.max(4) as usize, look.bold, look.face, look.size4)
    }
}

/// The row `at` stands on. A place where a long line wraps belongs to the row after it.
fn row_of(rows: &[(usize, usize)], at: usize) -> usize {
    rows.partition_point(|r| r.0 <= at).saturating_sub(1)
}

/// `caret`: the place that has to stay in sight; None shows the start.
pub(super) fn rows(s: &str, multi: bool, w: i32, h: i32, px: u16, look: &WidgetLook, caret: Option<usize>) -> Rows {
    let k = look.scale.max(1) as i32;
    if !multi {
        let to = caret.map_or(0, |c| width(&s[..c.min(s.len())], px, look));
        return Rows { rows: alloc::vec![(0, s.len())], top: 0, shift: (to - (w - k)).max(0) };
    }
    let mut rows = Vec::new();
    let max = (w.max(1) as i64) << 8;
    let mut start = 0;
    for line in s.split('\n') {
        let end = start + line.len();
        let (mut from, mut used, mut space) = (start, 0i64, None);
        for (i, c) in line.char_indices() {
            let i = start + i;
            let mut b = [0; 4];
            let c8 = c.encode_utf8(&mut b);
            let cw = if look.face != 0 {
                (host().measure_face_w256)(c8.as_bytes(), px4_of(px.max(4) as usize, look.size4), look.face, weight(look.bold)) as i64
            } else {
                (width(c8, px, look) as i64) << 8
            };
            // a space may hang over the edge
            if used + cw > max && c != ' ' && i > from {
                let cut = space.filter(|&p| p > from).unwrap_or(i);
                rows.push((from, cut));
                from = cut;
                used = (width(&s[cut..i], px, look) as i64) << 8;
                space = None;
            }
            used += cw;
            if c == ' ' {
                space = Some(i + 1);
            }
        }
        rows.push((from, end));
        start = end + 1;
    }
    let lh = line_height(px).max(1);
    // a row counts when no more than a third of it is cut away
    let shown = ((h - first_top(look, px) + lh / 3) / lh).max(1) as usize;
    let top = caret.map_or(0, |c| (row_of(&rows, c) + 1).saturating_sub(shown));
    Rows { rows, top, shift: 0 }
}

/// A field as it stands in the display list, for a host that edits its text.
pub struct Field<'a> {
    text: &'a str,
    multi: bool,
    w: i32,
    px: u16,
    look: &'a WidgetLook,
    view: Rows,
}

impl<'a> Field<'a> {
    /// `text`: the field's value; `at`: the caret (a byte offset on a letter's edge).
    pub fn new(item: &'a Item, text: &'a str, at: usize) -> Option<Self> {
        let Item::Widget { w, h, px, kind, look, .. } = item else { return None };
        let multi = *kind == ReplacedKind::TextArea;
        let view = rows(text, multi, *w, *h, *px, look, Some(at));
        Some(Field { text, multi, w: *w, px: *px, look, view })
    }

    /// The caret at `at`: x, y and height, from the item's top left corner.
    pub fn caret(&self, at: usize) -> (i32, i32, i32) {
        let r = row_of(&self.view.rows, at);
        let x = width(&self.text[self.view.rows[r].0..at], self.px, self.look) - self.view.shift;
        let row = r as i32 - self.view.top as i32;
        let lh = line_height(self.px);
        (x.min(self.w - 1), first_top(self.look, self.px) + row * lh, lh)
    }

    fn nearest(&self, row: usize, x: i32) -> usize {
        let (a, b) = self.view.rows[row];
        // the end of a wrapped row is the start of the next one
        let b = self.row(a).1.max(a).min(b);
        let at = |i: usize| width(&self.text[a..i], self.px, self.look);
        let edge = |mut i: usize| {
            while !self.text.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        // widths only grow: the last place left of x, then the closer one of it and the next
        let (mut lo, mut hi) = (a, b + 1);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if at(edge(mid)) <= x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let left = edge(lo);
        let right = self.text[left..b].chars().next().map_or(left, |c| left + c.len_utf8());
        if (at(right) - x).abs() < (x - at(left)).abs() { right } else { left }
    }

    /// The place in the text nearest to a point given from the item's top left corner.
    pub fn index(&self, x: i32, y: i32) -> usize {
        let row = (y - first_top(self.look, self.px)).div_euclid(line_height(self.px).max(1));
        let row = if self.multi { (self.view.top as i32 + row).clamp(0, self.view.rows.len() as i32 - 1) } else { 0 };
        self.nearest(row as usize, x + self.view.shift)
    }

    /// One row up or down from `at`; the start or end of the text beyond the first and last row.
    pub fn vertical(&self, at: usize, down: bool) -> usize {
        let r = row_of(&self.view.rows, at);
        if down && r + 1 == self.view.rows.len() {
            return self.text.len();
        }
        if !down && r == 0 {
            return 0;
        }
        let x = width(&self.text[self.view.rows[r].0..at], self.px, self.look);
        self.nearest(if down { r + 1 } else { r - 1 }, x)
    }

    /// The first and last place on the row of `at`.
    pub fn row(&self, at: usize) -> (usize, usize) {
        let r = row_of(&self.view.rows, at);
        let (a, b) = self.view.rows[r];
        let wrapped = self.view.rows.get(r + 1).is_some_and(|n| n.0 == b);
        let last = if wrapped { self.text[a..b].char_indices().last().map_or(b, |(i, _)| a + i) } else { b };
        (a, last)
    }
}
