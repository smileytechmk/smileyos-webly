#![no_std]
extern crate alloc;
use alloc::{format, string::String};
pub fn address_of(q: &str) -> Option<String> {
    let q = q.trim();
    if q.is_empty() || q.contains(' ') {
        return None;
    }
    let lower = q.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(String::from(q));
    }
    let host_end = q.find(['/', '?', '#']).unwrap_or(q.len());
    let host = &q[..host_end];
    let host_only = host.split(':').next().unwrap_or(host);
    let is_ip = !host_only.is_empty()
        && host_only.split('.').count() == 4
        && host_only
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()));
    if is_ip || host_only.eq_ignore_ascii_case("localhost") {
        return Some(format!("http://{}", q));
    }
    let tld = host_only.rsplit('.').next().unwrap_or("");
    if host_only.contains('.')
        && tld.len() >= 2
        && tld.len() <= 24
        && tld.bytes().all(|c| c.is_ascii_alphabetic())
        && !host_only.starts_with('.')
    {
        return Some(format!("https://{}", q));
    }
    None
}
pub fn url_plain(u: &str) -> &str {
    let u = u.split(['?', '#']).next().unwrap_or(u);
    let u = u
        .strip_prefix("https://")
        .or_else(|| u.strip_prefix("http://"))
        .unwrap_or(u);
    let u = u.strip_prefix("www.").unwrap_or(u);
    let u = u.strip_suffix('/').unwrap_or(u);
    if u.len() > 70 {
        let mut k = u.len() - 70;
        while !u.is_char_boundary(k) {
            k += 1;
        }
        &u[k..]
    } else {
        u
    }
}
pub fn web_search_url(q: &str) -> String {
    let mut u = String::from("https://html.duckduckgo.com/html/?kp=1&q=");
    smiley_web::url::percent_encode_component(q.trim(), &mut u);
    u
}
pub fn url_host(u: &str) -> &str {
    let u = u
        .strip_prefix("https://")
        .or_else(|| u.strip_prefix("http://"))
        .unwrap_or(u);
    let u = u.strip_prefix("www.").unwrap_or(u);
    u.split(['/', '?', '#']).next().unwrap_or(u)
}

/// Text of a page or style sheet: its byte order mark or declared charset, else UTF-8, else windows-1252.
pub fn decode(bytes: &[u8]) -> String {
    smiley_web::encoding::decode(bytes, "")
}

pub mod address;
pub mod find;
pub mod interaction;
pub mod page;
pub mod preview;
pub mod reader;
pub mod reading;
pub mod selection;
pub use page::{Action, Page};

use alloc::vec::Vec;
/// An address, its scroll position, and whether the page answered a sent form. Such a page
/// must never be asked for again without the reader: that could repeat an order.
pub type Entry = (String, i32, bool);

/// Apply only successful navigations. A failed request leaves the cursor untouched.
#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
    cursor: usize,
}
impl History {
    pub fn current(&self) -> Option<&str> {
        self.entries.get(self.cursor).map(|e| e.0.as_str())
    }
    pub fn relative(&self, delta: isize) -> Option<&str> {
        self.entries
            .get(self.cursor.checked_add_signed(delta)?)
            .map(|e| e.0.as_str())
    }
    pub fn posted(&self, delta: isize) -> bool {
        let i = self.cursor.checked_add_signed(delta);
        i.and_then(|i| self.entries.get(i)).is_some_and(|e| e.2)
    }
    /// The newest entries within `limit` bytes of addresses around the current one, for a
    /// host that has to start a new renderer.
    pub fn snapshot(&self, limit: usize) -> (&[Entry], usize) {
        let mut size = 0;
        let mut fits = |e: &Entry| {
            size += e.0.len() + 16;
            size <= limit
        };
        let (mut a, mut b) = (self.cursor, self.cursor);
        while b < self.entries.len() && fits(&self.entries[b]) {
            b += 1;
        }
        while a > 0 && b > self.cursor && fits(&self.entries[a - 1]) {
            a -= 1;
        }
        (&self.entries[a..b], self.cursor - a)
    }
    pub fn restored(mut entries: Vec<Entry>, cursor: usize) -> Self {
        entries.truncate(256);
        let cursor = cursor.min(entries.len().saturating_sub(1));
        Self { entries, cursor }
    }
    pub fn save_scroll(&mut self, scroll: i32) {
        if let Some(entry) = self.entries.get_mut(self.cursor) {
            entry.1 = scroll;
        }
    }
    pub fn scroll(&self) -> i32 {
        self.entries.get(self.cursor).map_or(0, |e| e.1)
    }
    pub fn commit(&mut self, url: String, delta: Option<isize>) {
        self.commit_answer(url, delta, false)
    }
    pub fn commit_answer(&mut self, url: String, delta: Option<isize>, posted: bool) {
        if let Some(i) = delta
            .and_then(|n| self.cursor.checked_add_signed(n))
            .filter(|&i| i < self.entries.len())
        {
            self.entries[i].0 = url;
            self.entries[i].2 = posted;
            self.cursor = i;
        } else if self.current() != Some(&url) || self.posted(0) != posted {
            self.entries.truncate(self.cursor + 1);
            self.entries.push((url, 0, posted));
            if self.entries.len() > 256 {
                self.entries.remove(0);
            }
            self.cursor = self.entries.len() - 1;
        }
    }
}
#[test]
fn navigation() {
    let mut h = History::default();
    for u in ["a", "b", "c"] {
        h.commit(u.into(), None)
    }
    assert_eq!(h.relative(-1), Some("b"));
    h.commit("b".into(), Some(-1));
    assert_eq!(h.relative(1), Some("c"));
    h.commit("d".into(), None);
    assert_eq!(h.relative(1), None);
    h.commit("e".into(), None);
    h.commit("d".into(), Some(-1));
    h.save_scroll(70);
    let (entries, cursor) = h.snapshot(4096);
    let copy = History::restored(entries.to_vec(), cursor);
    assert_eq!((copy.current(), copy.scroll()), (Some("d"), 70));
    assert_eq!((copy.relative(-1), copy.relative(1)), (h.relative(-1), Some("e")));
    // A tight limit keeps the current page and drops what is farthest away.
    let (entries, cursor) = h.snapshot(20);
    assert_eq!((entries.len(), entries[cursor].0.as_str()), (1, "d"));
    // The answer to a form is an entry of its own, also at the form's own address.
    h.commit_answer("d".into(), None, true);
    assert_eq!((h.relative(-1), h.posted(0), h.posted(-1)), (Some("d"), true, false));
    let (entries, cursor) = h.snapshot(4096);
    assert!(History::restored(entries.to_vec(), cursor).posted(0));
    assert!(History::restored(Vec::new(), 9).current().is_none());
    assert_eq!(address_of("example.org").unwrap(), "https://example.org");
    assert!(address_of("two words").is_none());
    assert!(address::self_test());
}
pub const HOME: &str = "webly://home/";
pub const ABOUT: &str = "webly://about/";
pub fn bundled(u: &str) -> Option<&'static str> {
    match u {
        HOME => Some(include_str!("../pages/home.html")),
        ABOUT => Some(include_str!("../pages/about.html")),
        _ => None,
    }
}
