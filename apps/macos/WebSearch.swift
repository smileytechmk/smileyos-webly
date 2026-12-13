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

  static func checkResults(_ data: Data) throws {
    if data.range(of: Data("anomaly-modal".utf8)) != nil {
      throw SearchError.verification
    }
  }

  enum SearchError: LocalizedError {
    case verification
    var errorDescription: String? {
      "DuckDuckGo requested verification. This preview can’t complete it. Try again later or enter a website address."
    }
  }
}
