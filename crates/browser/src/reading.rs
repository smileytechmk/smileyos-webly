//! Document decisions shared by native hosts. The host still validates and
//! authorizes the destination before performing any network request.
use alloc::string::String;
use smiley_web::url;

fn search_host(parts: &url::Parts<'_>) -> bool {
    let Some(host) = parts.authority else {
        return false;
    };
    let host = host.strip_suffix(":443").unwrap_or(host);
    parts.scheme.eq_ignore_ascii_case("https")
        && [
            "duckduckgo.com",
            "html.duckduckgo.com",
            "www.duckduckgo.com",
        ]
        .iter()
        .any(|name| host.eq_ignore_ascii_case(name))
}

/// DuckDuckGo's HTML links otherwise land on a script/refresh trampoline.
/// Decode once. Never treat an unrelated site's query as a redirect.
pub fn destination(href: String) -> Option<String> {
    let parts = url::split(&href);
    if !matches!(parts.path, "/l/" | "/l") || !search_host(&parts) {
        return Some(href);
    }
    let mut targets = parts.query?.split('&').filter_map(|param| {
        let (k, v) = param.split_once('=').unwrap_or((param, ""));
        (url::percent_decode(k) == "uddg").then_some(v)
    });
    let target = url::percent_decode(targets.next()?);
    if targets.next().is_some()
        || target
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let out = url::split(&target);
    let host = out.authority?;
    if !out.scheme.eq_ignore_ascii_case("https")
        || host.is_empty()
        || host.starts_with(':')
        || host.contains(['@', '%'])
    {
        return None;
    }
    Some(target)
}

pub fn article_anchor(address: &str) -> Option<&'static str> {
    let p = url::split(address);
    let host = p.authority?.strip_suffix(":443").unwrap_or(p.authority?);
    (p.scheme.eq_ignore_ascii_case("https")
        && !host.contains('@')
        && host.to_ascii_lowercase().ends_with(".wikipedia.org")
        && (p.path.starts_with("/wiki/") || p.query.is_some_and(|q| q.starts_with("curid="))))
    .then_some("firstHeading")
}

/// Keep document content reachable when a scripted sidebar cannot be opened.
/// A native results field replaces the site's form only in hosts that supply one.
pub fn adapt_html(html: &mut String, address: &str, scripted: bool, native_search: bool) {
    let p = url::split(address);
    let css = if search_host(&p)
        && matches!(p.path, "/" | "/html" | "/html/")
        && html.contains("result__a")
    {
        if native_search {
            html.push_str("<style>#header,.nav-link{display:none}</style>");
        }
        "#state_hidden,.result__icon,.result__extras__url span{display:none}
         body{max-width:760px;margin:0 auto;padding:10px 22px;background:#fff;color:#243644;font:16px/1.45 Arial}
         .result{padding:14px 0 18px;border-bottom:1px solid #dce3e8}
         .result__title{font-size:20px;margin:0 0 3px}
         .result__extras{font-size:14px;margin:0 0 6px}
         a{text-decoration:none}a.result__a{color:#1655ac}a.result__url{color:#127260}a.result__snippet{color:#2b3e4a}"
    } else if scripted {
        return;
    } else if html.contains("id=\"mdbook-page-wrapper\"") {
        "#mdbook-sidebar,#mdbook-sidebar-toggle,#mdbook-sidebar-resize-handle{display:none!important}
         #mdbook-page-wrapper{margin:0!important;transform:none!important;width:100%!important}"
    } else if html.contains("class=\"sphinxsidebar\"") {
        ".mobile-nav{display:none!important}
         div.sphinxsidebar,div.documentwrapper,div.bodywrapper{position:static!important;float:none!important;width:auto!important;margin:0!important;height:auto!important;overflow:visible!important}"
    } else if p.authority == Some("www.w3.org") && html.contains("threepart-f.css") {
        "div.map,div.banner{position:static!important;float:none!important;margin:12px 0!important;width:auto!important}"
    } else {
        return;
    };
    html.push_str("<style>");
    html.push_str(css);
    html.push_str("</style>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    #[test]
    fn results_are_scoped_and_decoded_once() {
        let prefix = "https://html.duckduckgo.com/l/?uddg=";
        assert_eq!(
            destination(format!(
                "{prefix}https%3A%2F%2Fexample.org%2F%3Fq%3DC%252B%252B%26a%3D1&rut=b"
            ))
            .as_deref(),
            Some("https://example.org/?q=C%2B%2B&a=1")
        );
        for bad in [
            "javascript:alert(1)",
            "https://bad@host/",
            "https://account%40host/",
            "https://a/%0a",
            "https://a/&uddg=https://b/",
            "http://example.org/",
            "https:///",
        ] {
            assert!(destination(format!("{prefix}{bad}")).is_none());
        }
        for host in [
            "duckduckgo.com.evil.test",
            "duckduckgo.com:8080",
            "someone@duckduckgo.com",
        ] {
            let u = format!("https://{host}/l/?uddg=https://example.org/");
            assert_eq!(destination(u.clone()), Some(u));
        }
    }
    #[test]
    fn article_and_results_respect_host_controls() {
        assert_eq!(
            article_anchor("https://en.wikipedia.org/wiki/Sun"),
            Some("firstHeading")
        );
        assert_eq!(
            article_anchor("https://en.wikipedia.org.example/wiki/Sun"),
            None
        );
        let mut html = String::from("<div class=\"result__a\"></div>");
        adapt_html(
            &mut html,
            "https://html.duckduckgo.com/html/?q=Sun",
            true,
            false,
        );
        assert!(html.contains("a.result__a") && !html.contains("#header"));
        let mut doc = String::from("<div class=\"sphinxsidebar\"></div>");
        adapt_html(&mut doc, "https://example.org/", true, false);
        assert!(!doc.contains("<style>"));
        adapt_html(&mut doc, "https://example.org/", false, false);
        assert!(doc.contains("position:static"));
    }
}
