use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

fn default_port(scheme: &str) -> u16 {
    if scheme == "https" { 443 } else { 80 }
}

impl Url {
    pub fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    pub fn host_header(&self) -> String {
        if self.port == default_port(&self.scheme) {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.host_header())
    }

    pub fn to_string(&self) -> String {
        format!("{}{}", self.origin(), self.path)
    }

    fn dir(&self) -> &str {
        let p = self.path.split(|c| c == '?' || c == '#').next().unwrap_or("/");
        match p.rfind('/') {
            Some(i) => &p[..=i],
            None => "/",
        }
    }
}

pub fn parse(input: &str) -> Result<Url, &'static str> {
    let s = input.trim();
    if s.is_empty() {
        return Err("empty address");
    }
    let (scheme, rest) = match s.find("://") {
        Some(i) => (s[..i].to_ascii_lowercase(), &s[i + 3..]),
        None => (String::from("http"), s),
    };
    if scheme != "http" && scheme != "https" {
        return Err("only http:// and https:// are supported");
    }
    let end = rest.find(|c| c == '/' || c == '?' || c == '#').unwrap_or(rest.len());
    let mut authority = &rest[..end];
    if let Some(at) = authority.rfind('@') {
        authority = &authority[at + 1..];
    }
    let (host, port) = match authority.rfind(':') {
        Some(i) if !authority[i + 1..].is_empty() && authority[i + 1..].bytes().all(|b| b.is_ascii_digit()) => {
            let p: u16 = authority[i + 1..].parse().map_err(|_| "bad port")?;
            (&authority[..i], p)
        }
        _ => (authority, default_port(&scheme)),
    };
    if host.is_empty() {
        return Err("missing host name");
    }
    let mut path = String::from(&rest[end..]);
    if let Some(h) = path.find('#') {
        path.truncate(h);
    }
    if path.is_empty() || path.starts_with('?') {
        path.insert(0, '/');
    }
    Ok(Url { scheme, host: host.to_ascii_lowercase(), port, path: encode_path(&path) })
}

fn encode_path(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for b in p.bytes() {
        if b <= 0x20 || b >= 0x7f || b == b'"' || b == b'<' || b == b'>' {
            out.push_str(&format!("%{:02X}", b));
        } else {
            out.push(b as char);
        }
    }
    out
}

fn normalize(path: &str) -> String {
    let (p, query) = match path.find('?') {
        Some(i) => (&path[..i], &path[i..]),
        None => (path, ""),
    };
    let mut parts: Vec<&str> = Vec::new();
    let trailing = p.ends_with('/') || p.ends_with("/.") || p.ends_with("/..");
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let mut out = String::from("/");
    out.push_str(&parts.join("/"));
    if trailing && out.len() > 1 {
        out.push('/');
    }
    out.push_str(query);
    out
}

pub fn resolve(base: &Url, href: &str) -> Result<Url, &'static str> {
    let h = href.trim();
    if h.contains("://") {
        return parse(h);
    }
    if let Some(rest) = h.strip_prefix("//") {
        return parse(&format!("{}://{}", base.scheme, rest));
    }
    let mut u = base.clone();
    if h.is_empty() || h.starts_with('#') {
        return Ok(u);
    }
    let joined = if h.starts_with('/') {
        h.to_string()
    } else if h.starts_with('?') {
        let p = base.path.split('?').next().unwrap_or("/");
        format!("{}{}", p, h)
    } else {
        format!("{}{}", base.dir(), h)
    };
    let joined = match joined.find('#') {
        Some(i) => String::from(&joined[..i]),
        None => joined,
    };
    u.path = encode_path(&normalize(&joined));
    Ok(u)
}

pub fn self_test() -> bool {
    let Ok(u) = parse("Example.com") else { return false };
    if u.to_string() != "http://example.com/" {
        return false;
    }
    let Ok(u) = parse("https://a.b:8443/x/y.html?q=1#frag") else { return false };
    if u.port != 8443 || u.path != "/x/y.html?q=1" || !u.is_https() {
        return false;
    }
    let base = parse("http://h/a/b/c.html").unwrap();
    let r = |s: &str| resolve(&base, s).map(|u| u.to_string()).unwrap_or_default();
    r("d.html") == "http://h/a/b/d.html"
        && r("../x") == "http://h/a/x"
        && r("/top") == "http://h/top"
        && r("//other.org/p") == "http://other.org/p"
        && r("?z=2") == "http://h/a/b/c.html?z=2"
        && r("https://s.org") == "https://s.org/"
}
