//! Minimal URL resolution (RFC 3986 reference resolution + dot segments).

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts<'a> {
    pub scheme: &'a str,
    /// Includes userinfo / port, without the leading "//".
    pub authority: Option<&'a str>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

pub fn split(u: &str) -> Parts<'_> {
    let (rest, fragment) = match u.find('#') {
        Some(i) => (&u[..i], Some(&u[i + 1..])),
        None => (u, None),
    };
    let (rest, query) = match rest.find('?') {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let (scheme, rest) = match scheme_end(rest) {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => ("", rest),
    };
    let (authority, path) = if let Some(r) = rest.strip_prefix("//") {
        let end = r.find('/').unwrap_or(r.len());
        (Some(&r[..end]), &r[end..])
    } else {
        (None, rest)
    };
    Parts { scheme, authority, path, query, fragment }
}

fn scheme_end(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return None;
    }
    for (i, &c) in b.iter().enumerate() {
        if c == b':' {
            return Some(i);
        }
        if !(c.is_ascii_alphanumeric() || c == b'+' || c == b'-' || c == b'.') {
            return None;
        }
    }
    None
}

fn remove_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segs: Vec<&str> = path.split('/').collect();
    let n = segs.len();
    for (i, s) in segs.iter().enumerate() {
        match *s {
            "." => {
                if i == n - 1 {
                    out.push("");
                }
            }
            ".." => {
                if out.len() > 1 {
                    out.pop();
                }
                if i == n - 1 {
                    out.push("");
                }
            }
            s => out.push(s),
        }
    }
    let mut r = out.join("/");
    if path.starts_with('/') && !r.starts_with('/') {
        r.insert(0, '/');
    }
    r
}

fn merge(base: &Parts, rel_path: &str) -> String {
    if base.authority.is_some() && base.path.is_empty() {
        let mut s = String::from("/");
        s.push_str(rel_path);
        return s;
    }
    match base.path.rfind('/') {
        Some(i) => {
            let mut s = String::from(&base.path[..=i]);
            s.push_str(rel_path);
            s
        }
        None => String::from(rel_path),
    }
}

fn build(scheme: &str, authority: Option<&str>, path: &str, query: Option<&str>, fragment: Option<&str>) -> String {
    let mut s = String::new();
    if !scheme.is_empty() {
        s.push_str(scheme);
        s.push(':');
    }
    if let Some(a) = authority {
        s.push_str("//");
        s.push_str(a);
    }
    s.push_str(path);
    if let Some(q) = query {
        s.push('?');
        s.push_str(q);
    }
    if let Some(f) = fragment {
        s.push('#');
        s.push_str(f);
    }
    s
}

/// Resolves `href` against `base` (both strings). Whitespace is trimmed and
/// backslashes treated as slashes like browsers do.
pub fn resolve(base: &str, href: &str) -> String {
    let h = href.trim();
    if h.len() > 5 && h.as_bytes()[..5].eq_ignore_ascii_case(b"data:") {
        // never "fixed up": a plain data: script may hold backslashes and '#'
        return String::from(h);
    }
    let owned;
    let h = if h.contains('\\') || h.contains(['\n', '\t', '\r']) {
        owned = h.replace('\\', "/").replace(['\n', '\t', '\r'], "");
        owned.as_str()
    } else {
        h
    };
    let r = split(h);
    let b = split(base);
    if !r.scheme.is_empty() {
        let scheme_l = r.scheme.to_ascii_lowercase();
        if matches!(scheme_l.as_str(), "http" | "https") && r.authority.is_none() && scheme_l == b.scheme.to_ascii_lowercase() {
            // "http:foo" relative form
            let p = if r.path.starts_with('/') { remove_dots(r.path) } else { remove_dots(&merge(&b, r.path)) };
            return build(b.scheme, b.authority, &p, r.query, r.fragment);
        }
        let p = if r.authority.is_some() { remove_dots(r.path) } else { String::from(r.path) };
        let p = if r.authority.is_some() && p.is_empty() { String::from("/") } else { p };
        return build(&scheme_l, r.authority, &p, r.query, r.fragment);
    }
    if r.authority.is_some() {
        let p = remove_dots(r.path);
        let p = if p.is_empty() { String::from("/") } else { p };
        return build(b.scheme, r.authority, &p, r.query, r.fragment);
    }
    if r.path.is_empty() {
        let q = r.query.or(b.query);
        return build(b.scheme, b.authority, if b.path.is_empty() && b.authority.is_some() { "/" } else { b.path }, q, r.fragment);
    }
    let p = if r.path.starts_with('/') { remove_dots(r.path) } else { remove_dots(&merge(&b, r.path)) };
    build(b.scheme, b.authority, &p, r.query, r.fragment)
}

/// Origin "scheme://host[:port]" of an absolute URL.
pub fn origin(u: &str) -> String {
    let p = split(u);
    build(p.scheme, p.authority, "", None, None)
}

pub fn host(u: &str) -> &str {
    let p = split(u);
    let a = p.authority.unwrap_or("");
    let a = a.rsplit('@').next().unwrap_or(a);
    match a.rfind(':') {
        Some(i) if !a.ends_with(']') => &a[..i],
        _ => a,
    }
}

/// URL without its #fragment.
pub fn without_fragment(u: &str) -> &str {
    match u.find('#') {
        Some(i) => &u[..i],
        None => u,
    }
}

pub fn percent_encode_component(s: &str, out: &mut String) {
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'*' => out.push(b as char),
            b' ' => out.push('+'),
            _ => {
                const H: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(H[(b >> 4) as usize] as char);
                out.push(H[(b & 15) as usize] as char);
            }
        }
    }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_urls_untouched() {
        let d = "data:text/javascript;base64,cmVxdWlyZUxhenko";
        assert_eq!(resolve("https://www.facebook.com/", d), d);
        let plain = "data:text/javascript,var s = 'a\\b'; // #x";
        assert_eq!(resolve("https://a/b/", plain), plain);
    }

    #[test]
    fn rfc3986_examples() {
        let b = "http://a/b/c/d;p?q";
        let cases = [
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("g/", "http://a/b/c/g/"),
            ("/g", "http://a/g"),
            ("//g", "http://g/"),
            ("?y", "http://a/b/c/d;p?y"),
            ("g?y", "http://a/b/c/g?y"),
            ("#s", "http://a/b/c/d;p?q#s"),
            ("", "http://a/b/c/d;p?q"),
            (".", "http://a/b/c/"),
            ("..", "http://a/b/"),
            ("../g", "http://a/b/g"),
            ("../../g", "http://a/g"),
            ("../../../g", "http://a/g"),
            ("https://x.org", "https://x.org/"),
            ("mailto:a@b", "mailto:a@b"),
        ];
        for (r, want) in cases {
            assert_eq!(resolve(b, r), want, "{}", r);
        }
        assert_eq!(resolve("https://site.mk/css/a.css", "../img/x.png"), "https://site.mk/img/x.png");
        assert_eq!(host("https://user@www.ex.com:8080/x"), "www.ex.com");
        assert_eq!(origin("https://www.ex.com/x?y"), "https://www.ex.com");
    }
}
