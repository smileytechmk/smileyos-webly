import Foundation

/// DuckDuckGo's HTML results use a script or a noscript refresh for outbound
/// links. Resolve that specific URL format before fetching the destination.
enum WebSearch {
  private static func parts(_ value: String) -> URLComponents? {
    guard let c = URLComponents(string: value), let url = c.url, secure(url),
      c.port == nil || c.port == 443,
      ["duckduckgo.com", "www.duckduckgo.com", "html.duckduckgo.com"].contains(
        c.host?.lowercased() ?? "")
    else { return nil }
    return c
  }

  static func destination(_ value: String) throws -> String {
    guard let c = parts(value) else { return value }
    if ["/l", "/l/"].contains(c.path) {
      let targets = (c.queryItems ?? []).filter { $0.name == "uddg" }
      guard targets.count == 1, let href = targets.first?.value,
        let target = URL(string: href), secure(target), target.host?.isEmpty == false
      else { throw URLError(.unsupportedURL) }
      return target.absoluteString
    }
    guard ["", "/", "/html", "/html/"].contains(c.path) else { return value }
    guard let query = term(value), !query.isEmpty else { return Place.web.location() }
    return results(query)
  }

  static func results(_ term: String) -> String {
    var c = URLComponents(string: "https://html.duckduckgo.com/html/")!
    c.queryItems = [.init(name: "kp", value: "1"), .init(name: "q", value: term)]
    c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
      .replacingOccurrences(of: "%20", with: "+")
    return c.string!
  }

  static func term(_ value: String) -> String? {
    guard var c = parts(value), ["", "/", "/html", "/html/"].contains(c.path) else { return nil }
    c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%20")
    return c.queryItems?.first { $0.name == "q" }?.value
  }

  /// Supply a narrow stylesheet for the HTML results. The provider's linked
  /// stylesheet is cross-origin and its POST controls have no usable page input.
  static func style(_ data: inout Data) throws {
    if data.range(of: Data("anomaly-modal".utf8)) != nil {
      throw SearchError.verification
    }
    guard data.range(of: Data("result__a".utf8)) != nil else { return }
    let css = """
      <style>
        #state_hidden, #header, .result__icon, .nav-link, .result__extras__url span {display:none}
        body{max-width:760px;margin:0 auto;padding:10px 22px;background:#fff;color:#243644;font:16px/1.45 Arial}
        .result{padding:14px 0 18px;border-bottom:1px solid #dce3e8}
        .result__title{font-size:20px;margin:0 0 3px}
        .result__extras{font-size:14px;margin:0 0 6px}
        a{text-decoration:none}
        a.result__a{color:#1655ac}
        a.result__url{color:#127260}
        a.result__snippet{color:#2b3e4a}
      </style>
      """
    let extra = Data(css.utf8)
    if data.count + extra.count <= 8 << 20 { data.append(extra) }
  }

  // Static documentation needs its menu in the page flow when the site's
  // script-driven sidebar cannot be toggled. Leave the article and links intact.
  static func staticLayout(_ data: inout Data, url: String) {
    let css: String
    if data.range(of: Data("id=\"mdbook-page-wrapper\"".utf8)) != nil {
      css = """
        #mdbook-sidebar, #mdbook-sidebar-toggle, #mdbook-sidebar-resize-handle {display:none!important}
        #mdbook-page-wrapper {margin:0!important;transform:none!important;width:100%!important}
        """
    } else if data.range(of: Data("class=\"sphinxsidebar\"".utf8)) != nil {
      css = """
        .mobile-nav{display:none!important}
        div.sphinxsidebar,div.documentwrapper,div.bodywrapper{position:static!important;float:none!important;width:auto!important;margin:0!important;height:auto!important;overflow:visible!important}
        """
    } else if URL(string: url)?.host == "www.w3.org"
      && data.range(of: Data("threepart-f.css".utf8)) != nil
    {
      css =
        "div.map,div.banner {position:static!important;float:none!important;margin:12px 0!important;width:auto!important}"
    } else {
      return
    }
    let extra = Data(("<style>" + css + "</style>").utf8)
    if data.count + extra.count <= 8 << 20 { data.append(extra) }
  }

  enum SearchError: LocalizedError {
    case verification
    var errorDescription: String? {
      "DuckDuckGo requested verification. This preview can’t complete it. Try again later or enter a website address."
    }
  }
}
