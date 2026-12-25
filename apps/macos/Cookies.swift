import Foundation

/// Cookies of the open session, in memory and shared by the tabs. Only the app sees them: no
/// renderer is ever told about one. macOS refuses cookies for other sites and for whole endings
/// such as co.uk; who gets them back is decided here.
enum Cookies {
  /// Whose request it is.
  enum Scope {
    /// Nobody's: no cookies are sent or kept.
    case none
    /// A page to show. `from` is the page whose link or form led here, nil if the reader did.
    case page(from: URL?)
  }
  private static func memory() -> HTTPCookieStorage {
    let jar = URLSessionConfiguration.ephemeral.httpCookieStorage!
    jar.cookieAcceptPolicy = .always
    return jar
  }
  private static let jar = memory()
  private static let probe = memory()
  private static let lock = NSLock()
  private static var sites: [String: String] = [:]

  /// The part of a host that one owner registered: example.co.uk for www.example.co.uk. macOS
  /// knows the public endings, and shows it by which cookies it takes.
  static func site(_ host: String) -> String {
    let host = host.lowercased()
    lock.lock()
    defer { lock.unlock() }
    if let known = sites[host] { return known }
    let labels = host.split(separator: ".")
    var found = host
    if labels.count > 1, !host.contains(":"), let url = URL(string: "https://\(host)/") {
      for n in 2...labels.count {
        let ending = labels.suffix(n).joined(separator: ".")
        let made = HTTPCookie.cookies(
          withResponseHeaderFields: ["Set-Cookie": "a=1; Path=/; Domain=" + ending], for: url)
        probe.setCookies(made, for: url, mainDocumentURL: url)
        let taken = probe.cookies ?? []
        for cookie in taken { probe.deleteCookie(cookie) }
        if !taken.isEmpty {
          found = ending
          break
        }
      }
    }
    if sites.count > 2000 { sites.removeAll() }
    sites[host] = found
    return found
  }
  static func sameSite(_ a: URL, _ b: URL) -> Bool {
    guard secure(a), secure(b), let x = a.host, let y = b.host else { return false }
    return site(x) == site(y)
  }

  /// The Cookie header for a request. A request that another site caused gets what SameSite
  /// allows: a link does not carry strict cookies, and a form only those marked as "None".
  static func header(for url: URL, method: String, _ scope: Scope) -> String? {
    guard case .page(let from) = scope, secure(url) else { return nil }
    let foreign = from.map { !sameSite($0, url) } ?? false
    let sent = (jar.cookies(for: url) ?? []).filter { cookie in
      guard foreign else { return true }
      let rule = cookie.sameSitePolicy?.rawValue.lowercased()
      return method == "GET" ? rule != "strict" : rule == "none"
    }
    return sent.isEmpty ? nil : HTTPCookie.requestHeaderFields(with: sent)["Cookie"]
  }
  static func keep(_ response: HTTPURLResponse, _ scope: Scope) {
    guard case .page = scope, let url = response.url, secure(url), let host = url.host,
      let fields = response.allHeaderFields as? [String: String]
    else { return }
    let owner = site(host)
    for cookie in HTTPCookie.cookies(withResponseHeaderFields: fields, for: url).prefix(100) {
      let all = (jar.cookies ?? []).filter {
        site($0.domain.trimmingCharacters(in: ["."])) == owner
      }
      let known = all.contains {
        $0.name == cookie.name && $0.domain == cookie.domain && $0.path == cookie.path
      }
      guard cookie.name.utf8.count + cookie.value.utf8.count <= 4096, known || all.count < 180
      else { continue }
      jar.setCookies([cookie], for: url, mainDocumentURL: url)
    }
  }
  static func clear() {
    for cookie in jar.cookies ?? [] { jar.deleteCookie(cookie) }
  }
}
