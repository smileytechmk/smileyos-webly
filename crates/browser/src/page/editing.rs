//! Typing into fields, choosing from lists and sending forms. The host supplies the keys,
//! shows the choices and makes the request; nothing here leaves the page by itself.
use super::Page;
use crate::interaction;
use alloc::{format, string::String, vec::Vec};
use smiley_web::{
    dom::{collapse_ws, Document, NodeId, NONE},
    forms::{self, is_disabled, Submission},
    layout::{build::input_kind, paint::Item, ReplacedKind},
    render::{field, UiState},
    url as wurl,
};

/// The most text one field takes.
const MOST: usize = 256 << 10;

/// What a click or key asks of the host.
pub enum Action {
    None,
    Open(String),
    /// `secret`: a password is among the fields.
    Submit { form: Submission, secret: bool },
    /// A list of choices to show at a place in the viewport: label and whether it can be chosen.
    Choose {
        items: Vec<(String, bool)>,
        selected: usize,
        rect: (i32, i32, i32, i32),
    },
    /// Something the reader should know, in a short sentence.
    Say(&'static str),
    /// Tab went past the last field, or before the first.
    Leave,
}

/// The field that takes the keys. Offsets are bytes of its value, on the edge of a letter.
pub(super) struct Field {
    node: NodeId,
    at: usize,
    anchor: usize,
    /// Text an input method is still composing.
    marked: Option<(usize, usize)>,
}
impl Field {
    pub(super) fn ui(&self) -> UiState {
        UiState {
            focus: self.node,
            caret: true,
            at: self.at,
            anchor: self.anchor,
            ..UiState::default()
        }
    }
    fn selection(&self) -> (usize, usize) {
        (self.at.min(self.anchor), self.at.max(self.anchor))
    }
}

/// What the host's text input needs to know about the focused field.
pub struct FieldState {
    /// The caret in the viewport: x, y, height.
    pub caret: (i32, i32, i32),
    /// Selection as UTF-16 offset and length, as input methods count.
    pub selection: (usize, usize),
    /// A password: the host keeps it out of the clipboard and away from other programs.
    pub secret: bool,
}

fn value(doc: &Document, n: NodeId) -> String {
    let Some(e) = doc.element(n) else {
        return String::new();
    };
    match &e.value {
        Some(v) => v.clone(),
        None if e.name == "textarea" => doc.text_content(n),
        None => e.attr("value").unwrap_or("").into(),
    }
}
fn button_type(doc: &Document, n: NodeId) -> &'static str {
    let ty = doc.attr(n, "type").unwrap_or("").trim().to_ascii_lowercase();
    match (doc.tag(n), ty.as_str()) {
        (_, "reset") => "reset",
        (_, "button") => "button",
        ("button", _) | ("input", "submit" | "image") => "submit",
        _ => "",
    }
}
fn takes_text(doc: &Document, n: NodeId) -> bool {
    doc.is_tag(n, "textarea")
        || doc.is_tag(n, "input")
            && matches!(input_kind(doc, n), ReplacedKind::TextInput | ReplacedKind::Password)
}
fn is_secret(doc: &Document, n: NodeId) -> bool {
    doc.is_tag(n, "input") && input_kind(doc, n) == ReplacedKind::Password
}
/// The text as the field shows it, and `at` in it: a password is one dot for each character.
fn shown_text(secret: bool, s: &str, at: usize) -> (String, usize) {
    const DOT: char = '\u{2022}';
    if !secret {
        return (s.into(), at);
    }
    let before = s[..at].chars().count() * DOT.len_utf8();
    (s.chars().map(|_| DOT).collect(), before)
}
/// The way back from a place in the shown text.
fn from_shown(secret: bool, s: &str, at: usize) -> usize {
    if !secret {
        return at;
    }
    s.char_indices().nth(at / 3).map_or(s.len(), |(i, _)| i)
}
/// The control a click on `n` is for, directly or through its label.
fn control_of(doc: &Document, n: NodeId) -> NodeId {
    let control = |n| matches!(doc.tag(n), "input" | "textarea" | "select" | "button");
    let mut c = n;
    while c != NONE {
        if control(c) {
            return c;
        }
        match doc.tag(c) {
            "a" => return NONE,
            "label" => {
                return match doc.attr(c, "for") {
                    Some(id) => Some(doc.get_element_by_id_in(doc.owner_doc(c), id)),
                    None => doc.descendants(c).find(|&d| control(d)),
                }
                .filter(|&d| d != NONE && control(d))
                .unwrap_or(NONE)
            }
            _ => c = doc.node(c).parent,
        }
    }
    NONE
}

/// Marks and joiners that belong to the letter before them.
fn joins(before: char, c: char) -> bool {
    before == '\u{200D}'
        || matches!(c as u32, 0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD | 0x64B..=0x65F
            | 0x93C | 0x93E..=0x94D | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200D | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}
fn next(s: &str, at: usize) -> usize {
    let mut it = s[at..].char_indices();
    let Some((_, mut last)) = it.next() else {
        return at;
    };
    let flag = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
    let mut pair = flag(last);
    for (i, c) in it {
        if !joins(last, c) && !(pair && flag(c)) {
            return at + i;
        }
        pair = false;
        last = c;
    }
    s.len()
}
fn previous(s: &str, at: usize) -> usize {
    // Letters can only be told apart from the front: start a little before.
    let mut from = at.saturating_sub(64);
    while !s.is_char_boundary(from) {
        from -= 1;
    }
    while from < at {
        let n = next(s, from);
        if n >= at {
            return from;
        }
        from = n;
    }
    0
}
fn word(s: &str, at: usize, forward: bool) -> usize {
    let mut seen = false;
    let mut stop = |c: char| {
        let letter = c.is_alphanumeric() || c == '_' || joins(' ', c);
        seen |= letter;
        seen && !letter
    };
    if forward {
        s[at..].char_indices().find(|&(_, c)| stop(c)).map_or(s.len(), |(i, _)| at + i)
    } else {
        s[..at].char_indices().rev().find(|&(_, c)| stop(c)).map_or(0, |(i, c)| i + c.len_utf8())
    }
}
/// Byte offset of a UTF-16 offset.
fn from_utf16(s: &str, units: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= units {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}
fn utf16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

impl Page {
    /// A click in the viewport. Bundled pages keep their own scripts' behaviour.
    pub fn press(&mut self, x: f32, y: f32) -> Action {
        self.menu = NONE;
        if self.script.is_none() {
            let n = self.hit(x, y);
            let c = control_of(&self.doc, n);
            let toggle = matches!(
                input_kind(&self.doc, c),
                ReplacedKind::Checkbox | ReplacedKind::Radio
            );
            if c != NONE && !(self.doc.is_tag(c, "input") && toggle) {
                self.field = None;
                return self.press_control(c, (n == c).then_some((x, y)));
            }
            self.field = None;
            if c != NONE && is_disabled(&self.doc, c) {
                return Action::None;
            }
        }
        self.click(x, y).map_or(Action::None, Action::Open)
    }
    fn press_control(&mut self, c: NodeId, point: Option<(f32, f32)>) -> Action {
        if is_disabled(&self.doc, c) {
            return Action::None;
        }
        if takes_text(&self.doc, c) {
            let text = value(&self.doc, c);
            self.focus(c, text.len());
            if let (Some((x, y)), Some((item, scroll))) = (point, self.field_item(c)) {
                let Item::Widget { x: left, y: top, .. } = item else {
                    return Action::None;
                };
                // An unfocused field shows the start of its text.
                let secret = is_secret(&self.doc, c);
                let (shown, _) = shown_text(secret, &text, 0);
                let at = field::Field::new(item, &shown, 0)
                    .map_or(0, |f| f.index(x as i32 - left, y as i32 + scroll - top));
                self.focus(c, from_shown(secret, &text, at));
            }
            if is_secret(&self.doc, c) {
                return Action::Say("Webly does not save passwords. Check the address first.");
            }
            return Action::None;
        }
        if self.doc.is_tag(c, "select") {
            return self.open_menu(c);
        }
        match button_type(&self.doc, c) {
            "submit" => self.submit(c),
            "reset" => self.reset(c),
            "button" => Action::Say("This button needs scripts, which are not available yet."),
            _ => match input_kind(&self.doc, c) {
                ReplacedKind::File => Action::Say("File uploads are not available yet."),
                _ => Action::Say("This kind of field is not available yet."),
            },
        }
    }
    fn focus(&mut self, node: NodeId, at: usize) {
        self.field = Some(Field {
            node,
            at,
            anchor: at,
            marked: None,
        });
    }
    /// The field's place in the display list and the scroll offset that applies to it.
    fn field_item(&self, node: NodeId) -> Option<(&Item, i32)> {
        let is = |i: &&Item| matches!(i, Item::Widget { node: n, .. } if *n == node);
        let list = &self.frame.layout.list;
        let page = list.items.iter().find(is).map(|i| (i, self.scroll));
        page.or_else(|| list.fixed.iter().find(is).map(|i| (i, 0)))
    }
    pub fn field_state(&self) -> Option<FieldState> {
        let f = self.field.as_ref()?;
        let text = value(&self.doc, f.node);
        let (item, scroll) = self.field_item(f.node)?;
        let Item::Widget { x, y, .. } = item else {
            return None;
        };
        let secret = is_secret(&self.doc, f.node);
        let (shown, at) = shown_text(secret, &text, f.at);
        let (cx, cy, h) = field::Field::new(item, &shown, at)?.caret(at);
        let (a, b) = f.selection();
        Some(FieldState {
            caret: (x + cx, y + cy - scroll, h),
            selection: (utf16(&text[..a]), utf16(&text[a..b])),
            secret,
        })
    }
    /// Boxes of the fields that take text, for the host's pointer.
    pub fn field_boxes(&self) -> Vec<(i32, i32, i32, i32)> {
        let list = &self.frame.layout.list;
        let mut out = Vec::new();
        for (items, scroll) in [(&list.items, self.scroll), (&list.fixed, 0)] {
            for item in items {
                if let Item::Widget { x, y, w, h, node, .. } = item {
                    let y = y - scroll;
                    if y < self.env.height as i32
                        && y + h > 0
                        && self.script.is_none()
                        && takes_text(&self.doc, *node)
                        && !is_disabled(&self.doc, *node)
                    {
                        out.push((*x, y, *w, *h));
                    }
                }
            }
        }
        out
    }
    /// The selected text of the focused field, if there is any. Never of a password.
    pub fn field_selection(&self) -> Option<String> {
        let f = self.field.as_ref()?;
        if is_secret(&self.doc, f.node) {
            return Some(String::new());
        }
        let (a, b) = f.selection();
        (a < b).then(|| value(&self.doc, f.node)[a..b].into())
    }
    fn set_value(&mut self, node: NodeId, text: String) {
        if let Some(e) = self.doc.element_mut(node) {
            e.value = Some(text);
            self.doc.form_generation += 1;
        }
    }

    /// A key or text for the focused field. `extend` keeps the other end of the selection;
    /// `replace` is a UTF-16 range an input method wants to change instead of the selection.
    pub fn edit(
        &mut self,
        op: &str,
        extend: bool,
        text: &str,
        replace: Option<(usize, usize)>,
    ) -> Action {
        if op == "tab" || op == "backtab" {
            return self.tab(op == "tab");
        }
        let Some(mut f) = self.field.take() else {
            return Action::None;
        };
        let node = f.node;
        let s = value(&self.doc, node);
        let multi = self.doc.is_tag(node, "textarea");
        let secret = is_secret(&self.doc, node);
        let mut say = Action::None;
        let marking = op == "mark";
        if !marking && op != "insert" {
            f.marked = None;
        }
        let motion = {
            // Words and widths of a password stay private: the keys see one long word.
            let shown = self
                .field_item(node)
                .filter(|_| !secret)
                .and_then(|(item, _)| field::Field::new(item, &s, f.at));
            let row = shown.as_ref().map_or((0, s.len()), |v| v.row(f.at));
            let (a, b) = f.selection();
            // An arrow without Shift first closes the selection.
            let close = a < b && !extend;
            Some(match op {
                "left" if close => a,
                "right" if close => b,
                "left" | "deleteBack" => previous(&s, f.at),
                "right" | "deleteForward" => next(&s, f.at),
                "wordLeft" | "deleteWordBack" | "up" if secret => 0,
                "wordRight" | "deleteWordForward" | "down" if secret => s.len(),
                "wordLeft" | "deleteWordBack" => word(&s, f.at, false),
                "wordRight" | "deleteWordForward" => word(&s, f.at, true),
                "up" | "down" => shown.map_or(f.at, |v| v.vertical(f.at, op == "down")),
                "start" | "deleteToStart" => row.0,
                "end" | "deleteToEnd" => row.1,
                "top" => 0,
                "bottom" => s.len(),
                _ => f.at,
            })
        }
        .unwrap_or(f.at);
        let mut change: Option<((usize, usize), String)> = None;
        match op {
            "enter" if !multi => {
                self.field = Some(f);
                return self.implicit_submit(node);
            }
            "enter" => change = Some((f.selection(), "\n".into())),
            "blur" => return Action::None,
            "selectAll" => (f.anchor, f.at) = (0, s.len()),
            "unmark" => {}
            "insert" | "mark" => {
                let range = match replace {
                    Some((from, n)) => (from_utf16(&s, from), from_utf16(&s, from.saturating_add(n))),
                    None => f.marked.unwrap_or_else(|| f.selection()),
                };
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                let clean = text
                    .chars()
                    .filter(|&c| c == '\t' || c == '\n' && multi || !c.is_control())
                    .collect();
                change = Some((range, clean));
            }
            _ if op.starts_with("delete") => {
                let (a, b) = f.selection();
                let range = if a < b { (a, b) } else { (f.at.min(motion), f.at.max(motion)) };
                change = Some((range, String::new()));
            }
            _ => {
                f.at = motion;
                if !extend {
                    f.anchor = motion;
                }
            }
        }
        if let Some(((a, b), mut new)) = change {
            if self.doc.attr(node, "readonly").is_some() {
                say = Action::Say("This field can only be read.");
            } else {
                let most = self.doc.attr(node, "maxlength").and_then(|m| m.trim().parse().ok());
                let units = most
                    .unwrap_or(usize::MAX)
                    .saturating_sub(utf16(&s[..a]) + utf16(&s[b..]));
                let room = MOST.saturating_sub(s.len() - (b - a));
                let mut end = 0;
                while end < new.len() {
                    let n = next(&new, end);
                    if n > room || utf16(&new[..n]) > units {
                        say = Action::Say("This field does not take more text.");
                        break;
                    }
                    end = n;
                }
                new.truncate(end);
                f.marked = (marking && end > 0).then_some((a, a + end));
                f.at = a + end;
                f.anchor = f.at;
                self.set_value(node, format!("{}{new}{}", &s[..a], &s[b..]));
            }
        }
        self.field = Some(f);
        self.reveal();
        say
    }
    /// Scroll the page so that the caret can be seen.
    fn reveal(&mut self) {
        let Some(f) = self.field.as_ref() else { return };
        if !self.field_item(f.node).is_some_and(|(_, scroll)| scroll == self.scroll) {
            return;
        }
        if let Some(FieldState { caret: (_, y, h), .. }) = self.field_state() {
            let height = self.env.height as i32;
            if y < 0 {
                self.scroll_by(y - 24);
            } else if y + h > height {
                self.scroll_by(y + h - height + 24);
            }
        }
    }
    /// Move to the next or previous field that takes text.
    fn tab(&mut self, forward: bool) -> Action {
        if self.script.is_some() {
            return Action::Leave;
        }
        let list = &self.frame.layout.list;
        let mut fields: Vec<NodeId> = list
            .items
            .iter()
            .chain(&list.fixed)
            .filter_map(|i| match i {
                Item::Widget { node, .. } => Some(*node),
                _ => None,
            })
            .filter(|&n| takes_text(&self.doc, n) && !is_disabled(&self.doc, n))
            .filter(|&n| self.doc.attr(n, "tabindex").is_none_or(|t| !t.trim().starts_with('-')))
            .collect();
        // Document order, whatever is painted first.
        let order: Vec<NodeId> = self
            .doc
            .descendants(self.doc.root)
            .filter(|n| fields.contains(n))
            .collect();
        fields = order;
        let now = self.field.take().and_then(|f| fields.iter().position(|&n| n == f.node));
        let to = match (now, forward) {
            (None, true) => Some(0),
            (None, false) => fields.len().checked_sub(1),
            (Some(i), true) => Some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        let Some(&n) = to.and_then(|i| fields.get(i)) else {
            return Action::Leave;
        };
        let end = value(&self.doc, n).len();
        self.focus(n, end);
        if let Some(f) = &mut self.field {
            f.anchor = 0;
        }
        self.reveal();
        Action::None
    }

    fn options(&self, select: NodeId) -> Vec<NodeId> {
        let options = self.doc.descendants(select);
        options.filter(|&o| self.doc.is_tag(o, "option")).take(1000).collect()
    }
    fn open_menu(&mut self, c: NodeId) -> Action {
        if self.doc.attr(c, "multiple").is_some() {
            return Action::Say("Lists with several choices are not available yet.");
        }
        let Some((Item::Widget { x, y, w, h, .. }, scroll)) = self.field_item(c) else {
            return Action::None;
        };
        let rect = (*x, y - scroll, *w, *h);
        let options = self.options(c);
        let chosen = self.doc.element(c).and_then(|e| e.value.clone());
        let selected = options.iter().position(|&o| match &chosen {
            Some(v) => *v == forms::option_value(&self.doc, o),
            None => self.doc.attr(o, "selected").is_some(),
        });
        let items = options
            .iter()
            .map(|&o| {
                let label = collapse_ws(&self.doc.text_content(o));
                (label.chars().take(200).collect(), !is_disabled(&self.doc, o))
            })
            .collect();
        self.menu = c;
        Action::Choose {
            items,
            selected: selected.unwrap_or(0),
            rect,
        }
    }
    /// The reader picked a choice of the list shown last.
    pub fn choose(&mut self, index: usize) {
        let select = core::mem::replace(&mut self.menu, NONE);
        if select == NONE {
            return;
        }
        if let Some(&o) = self.options(select).get(index) {
            if !is_disabled(&self.doc, o) {
                let v = forms::option_value(&self.doc, o);
                self.set_value(select, v);
            }
        }
    }

    fn form_fields(&self, form: NodeId) -> Vec<NodeId> {
        self.doc
            .descendants(self.doc.top_of(form))
            .filter(|&n| matches!(self.doc.tag(n), "input" | "textarea" | "select" | "button"))
            .filter(|&n| forms::form_of(&self.doc, n) == form && !is_disabled(&self.doc, n))
            .collect()
    }
    fn reset(&mut self, from: NodeId) -> Action {
        let form = forms::form_of(&self.doc, from);
        if form != NONE {
            for n in self.form_fields(form) {
                if let Some(e) = self.doc.element_mut(n) {
                    (e.value, e.checked) = (None, None);
                }
            }
            self.doc.form_generation += 1;
        }
        Action::None
    }
    /// Enter in a single line field: press the form's first submit button, as browsers do.
    fn implicit_submit(&mut self, from: NodeId) -> Action {
        let form = forms::form_of(&self.doc, from);
        if form == NONE {
            return Action::None;
        }
        let button = self
            .doc
            .descendants(self.doc.top_of(form))
            .find(|&n| button_type(&self.doc, n) == "submit" && forms::form_of(&self.doc, n) == form);
        match button {
            Some(b) if is_disabled(&self.doc, b) => Action::None,
            Some(b) => self.submit(b),
            None => {
                let fields = self.form_fields(form);
                let lines = fields.iter().filter(|&&n| {
                    self.doc.is_tag(n, "input") && takes_text(&self.doc, n) && self.shown(n)
                });
                if lines.count() == 1 {
                    self.submit(form)
                } else {
                    Action::None
                }
            }
        }
    }
    fn shown(&self, n: NodeId) -> bool {
        self.field_item(n).is_some()
    }
    /// Is a field with `required` still empty?
    fn missing(&self, n: NodeId) -> bool {
        let doc = &self.doc;
        let checked = |n| {
            let e = doc.element(n);
            e.is_some_and(|e| e.checked.unwrap_or_else(|| e.has_attr("checked")))
        };
        if doc.attr(n, "required").is_none() || !self.shown(n) {
            return false;
        }
        match doc.tag(n) {
            "select" => {
                let options = self.options(n);
                let chosen = doc.element(n).and_then(|e| e.value.clone()).or_else(|| {
                    let selected = |&&o: &&NodeId| doc.attr(o, "selected").is_some();
                    let o = options.iter().find(selected).or(options.first())?;
                    Some(forms::option_value(doc, *o))
                });
                chosen.is_none_or(|v| v.is_empty())
            }
            "button" => false,
            _ => match input_kind(doc, n) {
                ReplacedKind::Checkbox if doc.is_tag(n, "input") => !checked(n),
                ReplacedKind::Radio if doc.is_tag(n, "input") => {
                    !interaction::radio_peers(doc, n).into_iter().any(checked)
                }
                _ => value(doc, n).is_empty(),
            },
        }
    }
    /// Builds the request for `from`, a submit button or the form itself.
    fn submit(&mut self, from: NodeId) -> Action {
        let doc = &self.doc;
        let form = forms::form_of(doc, from);
        if form == NONE {
            return Action::Say("This button needs scripts, which are not available yet.");
        }
        let fields = self.form_fields(form);
        let is = |n: NodeId, kind| doc.is_tag(n, "input") && input_kind(doc, n) == kind;
        let secret = fields.iter().any(|&n| is_secret(doc, n) && !value(doc, n).is_empty());
        if doc.attr(form, "novalidate").is_none() && doc.attr(from, "formnovalidate").is_none() {
            if let Some(n) = fields.iter().copied().find(|&n| self.missing(n)) {
                if is(n, ReplacedKind::File) {
                    return Action::Say("This form needs a file. Uploads are not available yet.");
                }
                if takes_text(doc, n) {
                    self.focus(n, 0);
                    self.reveal();
                }
                return Action::Say("Fill in the required fields first. Nothing was sent.");
            }
        }
        let method = doc.attr(from, "formmethod").or_else(|| doc.attr(form, "method"));
        if method.is_some_and(|m| m.trim().eq_ignore_ascii_case("dialog")) {
            return Action::Say("This button needs scripts, which are not available yet.");
        }
        let Some(s) = forms::submission(doc, &self.base, from) else {
            return Action::Say("This form needs scripts, which are not available yet.");
        };
        if !wurl::split(&s.url).scheme.eq_ignore_ascii_case("https") {
            return Action::Say("This form does not use a secure connection. Nothing was sent.");
        }
        // Addresses end up in the history and in the logs of servers.
        if secret && s.body.is_none() {
            return Action::Say("This form would show your password in the address. Nothing was sent.");
        }
        let host = wurl::host(&s.url);
        if interaction::is_local_host(host)
            && !interaction::is_local_host(wurl::host(&self.base))
        {
            return Action::Say("This form points into your local network. Nothing was sent.");
        }
        if s.url.len() > 32 << 10 || s.body.as_ref().is_some_and(|b| b.len() > 2 << 20) {
            return Action::Say("There is too much text for this form. Nothing was sent.");
        }
        Action::Submit { form: s, secret }
    }
}
