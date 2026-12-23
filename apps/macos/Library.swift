import Foundation

struct Link {
  let url: String
  let title: String
  var detail: String = ""
  var thumbnail: URL?
}

// Only explicit pins survive the end of a session. Back/forward is owned by each renderer.
struct Visits {
  private(set) var items: [Link] = []
  mutating func record(_ link: Link) {
    items.insert(link, at: 0)
    if items.count > 256 { items.removeLast() }
  }
  func unique(ranked: Bool) -> [Link] {
    var counts: [String: Int] = [:]
    var pages: [Link] = []
    for item in items {
      if counts[item.url] == nil { pages.append(item) }
      counts[item.url, default: 0] += 1
    }
    guard ranked else { return pages }
    return pages.sorted { counts[$0.url, default: 0] > counts[$1.url, default: 0] }.map { item in
      var link = item
      let n = counts[item.url, default: 0]
      link.detail = n == 1 ? "1 visit" : "\(n) visits"
      return link
    }
  }
}

enum Place: String {
  case home, wikipedia, pictures, web, pins, history

  var title: String {
    switch self {
    case .home: return "Webly"
    case .wikipedia: return "Wikipedia"
    case .pictures: return "Pictures"
    case .web: return "Web"
    case .pins: return "Pinned"
    case .history: return "History"
    }
  }
  func location(_ term: String = "") -> String {
    var parts = URLComponents()
    parts.scheme = "webly"
    parts.host = rawValue
    parts.path = "/"
    if !term.isEmpty { parts.queryItems = [URLQueryItem(name: "q", value: term)] }
    return parts.string!
  }
  static func parse(_ address: String) -> (Place, String)? {
    guard let p = URLComponents(string: address), p.scheme == "webly", let host = p.host,
      let place = Place(rawValue: host), p.user == nil, p.password == nil,
      p.port == nil, p.fragment == nil, p.path.isEmpty || p.path == "/"
    else { return nil }
    let term = p.queryItems?.first(where: { $0.name == "q" })?.value ?? ""
    guard term.isEmpty || place == .wikipedia || place == .pictures else { return nil }
    return (place, term)
  }
}

enum Learning {
  private struct Response: Decodable {
    struct Page: Decodable {
      struct Image: Decodable { let thumburl: URL? }
      let pageid: Int
      let index: Int
      let title: String
      let description: String?
      let imageinfo: [Image]?
    }
    struct Query: Decodable { let pages: [Page]? }
    let query: Query?
    let error: ErrorMessage?
    struct ErrorMessage: Decodable { let code: String }
  }

  private struct Busy: LocalizedError {
    var errorDescription: String? { "Wikimedia’s search is busy. Try again in a minute." }
  }
  private static func ask(_ url: URL) async throws -> Response {
    let (_, bytes) = try await Network.get(
      url, origin: url, kind: .search, cache: .reloadIgnoringLocalCacheData)
    return try JSONDecoder().decode(Response.self, from: bytes)
  }

  static func search(_ term: String, pictures: Bool) async throws -> [Link] {
    let site = pictures ? "https://commons.wikimedia.org" : "https://en.wikipedia.org"
    var api = URLComponents(string: site + "/w/api.php")!
    var args = [
      "action": "query", "format": "json", "formatversion": "2", "generator": "search",
      "gsrsearch": term, "gsrlimit": pictures ? "9" : "10",
      "gsrnamespace": pictures ? "6" : "0", "prop": pictures ? "imageinfo" : "description",
    ]
    if pictures {
      args["iiprop"] = "url"
      args["iiurlwidth"] = "500"
    }
    api.queryItems = args.sorted { $0.key < $1.key }.map { URLQueryItem(name: $0, value: $1) }
    // MediaWiki parses '+' as a space, even for literal plus signs in a query.
    api.percentEncodedQuery = api.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
    guard let url = api.url else { throw URLError(.badURL) }
    var result = try await ask(url)
    // Wikimedia's search is often busy for a moment. Ask twice more before giving up.
    for wait in [1, 3] as [UInt64] where result.error?.code.contains("too-busy") == true {
      try await Task.sleep(nanoseconds: wait * 1_000_000_000)
      result = try await ask(url)
    }
    if let error = result.error {
      throw error.code.contains("too-busy") ? Busy() : URLError(.badServerResponse)
    }
    return (result.query?.pages ?? []).sorted { $0.index < $1.index }.map { page in
      let name =
        pictures && page.title.hasPrefix("File:") ? String(page.title.dropFirst(5)) : page.title
      return Link(
        url: "\(site)/?curid=\(page.pageid)", title: name,
        detail: pictures ? "Wikimedia Commons" : page.description ?? "Wikipedia",
        thumbnail: pictures ? page.imageinfo?.first?.thumburl : nil)
    }
  }

  static func isCommonsImage(_ url: URL) -> Bool {
    secure(url) && (url.port == nil || url.port == 443)
      && ["thumb.wikimedia.org", "upload.wikimedia.org"].contains(url.host?.lowercased() ?? "")
      && url.standardized.path.hasPrefix("/wikipedia/commons/")
  }

  static func wikipediaThumbnail(_ url: URL, from page: URL) -> Bool {
    secure(page) && (page.port == nil || page.port == 443)
      && page.host?.lowercased().hasSuffix(".wikipedia.org") == true
      && isCommonsImage(url) && url.standardized.path.hasPrefix("/wikipedia/commons/thumb/")
  }

  static func thumbnail(
    _ url: URL, cache: URLRequest.CachePolicy = .useProtocolCachePolicy
  ) async throws -> Data {
    guard isCommonsImage(url) else { throw URLError(.unsupportedURL) }
    return try await Network.get(url, origin: url, kind: .thumbnail, cache: cache).1
  }
}
