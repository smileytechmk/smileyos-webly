import Foundation

func secure(_ u: URL) -> Bool {
  u.scheme?.lowercased() == "https" && u.host != nil && u.user == nil && u.password == nil
}
/// The same rule as is_local_host in crates/browser. The renderer applies it first, but a page may
/// have taken the renderer over, so its word is not enough.
func isLocalHost(_ host: String) -> Bool {
  let h = host.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "."))
  let labels = h.split(separator: ".", omittingEmptySubsequences: false)
  guard labels.count > 1, !h.contains(":"), let last = labels.last else { return true }
  if last.first.map({ $0.isASCII && $0.isNumber }) ?? true {
    let parts = labels.compactMap { UInt8($0) }
    guard labels.count == 4, parts.count == 4 else { return true }
    switch (parts[0], parts[1]) {
    case (0, _), (10, _), (127, _), (169, 254), (192, 168), (100, 64..<128), (172, 16..<32):
      return true
    default: return parts[0] >= 224
    }
  }
  return ["localhost", "local", "internal", "lan", "home", "arpa"].contains(last)
}
/// May a page make Webly contact this address by itself? Sites must not reach the local network.
func mayContact(_ url: URL, from page: URL?) -> Bool {
  guard secure(url), let host = url.host else { return false }
  return !isLocalHost(host) || page?.host.map(isLocalHost) == true
}
func sameOrigin(_ a: URL, _ b: URL) -> Bool {
  secure(a) && secure(b) && a.host?.lowercased() == b.host?.lowercased()
    && (a.port ?? 443) == (b.port ?? 443)
}
// One transfer. Checks redirects and headers before accepting a body, and stops at the size limit.
private final class Download: NSObject, URLSessionDataDelegate, @unchecked Sendable {
  private let origin: URL?
  private let kind: Network.Resource
  private let limit: Int
  // Delegate calls arrive on the session's serial queue. The continuation is set before resume.
  private var data = Data()
  private var failure: Error?
  private var posted = false
  private var continuation: CheckedContinuation<(URL, Data), Error>?
  private let cookies: Cookies.Scope
  init(origin: URL?, kind: Network.Resource, cookies: Cookies.Scope) {
    self.origin = origin
    self.kind = kind
    self.cookies = cookies
    limit = origin == nil ? 8 << 20 : 2 << 20
  }
  /// Did the last request, after any redirects, still carry the form?
  var answersForm: Bool { posted }
  private func addCookies(_ request: URLRequest) -> URLRequest {
    var request = request
    let method = request.httpMethod ?? "GET"
    // Also takes away what a request before a redirect carried.
    let header = request.url.flatMap { Cookies.header(for: $0, method: method, cookies) }
    request.setValue(header, forHTTPHeaderField: "Cookie")
    return request
  }
  func run(_ request: URLRequest) async throws -> (URL, Data) {
    let request = addCookies(request)
    posted = request.httpMethod == "POST"
    let task = Network.session.dataTask(with: request)
    task.delegate = self
    return try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation {
        continuation = $0
        task.resume()
      }
    } onCancel: {
      task.cancel()
    }
  }
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) {
    Cookies.keep(response, cookies)
    guard let u = request.url, secure(u), origin.map({ sameOrigin($0, u) }) ?? true else {
      completionHandler(nil)
      return
    }
    // The reader sent the form, and maybe a password, to one site only.
    if request.httpMethod == "POST", response.url.map({ Cookies.sameSite($0, u) }) != true {
      failure = Network.Refused.formPassedOn(u.host ?? "")
      completionHandler(nil)
      return
    }
    posted = request.httpMethod == "POST"
    completionHandler(addCookies(request))
  }
  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, willCacheResponse kept: CachedURLResponse,
    completionHandler: @escaping (CachedURLResponse?) -> Void
  ) {
    // A page from memory must not bring back a cookie that has changed since.
    guard let http = kept.response as? HTTPURLResponse, let url = http.url,
      var fields = http.allHeaderFields as? [String: String],
      let name = fields.keys.first(where: { $0.lowercased() == "set-cookie" })
    else {
      completionHandler(kept)
      return
    }
    fields[name] = nil
    let clean = HTTPURLResponse(
      url: url, statusCode: http.statusCode, httpVersion: "HTTP/1.1", headerFields: fields)
    completionHandler(
      clean.map {
        CachedURLResponse(
          response: $0, data: kept.data, userInfo: kept.userInfo, storagePolicy: kept.storagePolicy)
      })
  }
  private func check(_ response: URLResponse) throws {
    guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
      let final = http.url, secure(final)
    else { throw URLError(.badServerResponse) }
    let type = http.mimeType ?? ""
    let accepted: Bool
    switch kind {
    case .document: accepted = ["text/html", "application/xhtml+xml"].contains(type)
    case .stylesheet: accepted = type == "text/css"
    case .image, .thumbnail: accepted = type.hasPrefix("image/")
    case .search: accepted = type == "application/json"
    }
    guard accepted else {
      if kind == .document {
        let format =
          type == "application/pdf"
          ? "pdf"
          : type.hasPrefix("audio/") ? "audio" : type.hasPrefix("video/") ? "video" : "other"
        throw Network.UnsupportedDocument(url: final, format: format)
      }
      throw URLError(.cannotDecodeContentData)
    }
    guard response.expectedContentLength <= limit else {
      throw URLError(.dataLengthExceedsMaximum)
    }
  }
  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
  ) {
    do {
      if let failure { throw failure }
      if let http = response as? HTTPURLResponse { Cookies.keep(http, cookies) }
      try check(response)
      completionHandler(.allow)
    } catch {
      failure = error
      completionHandler(.cancel)
    }
  }
  func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive part: Data) {
    guard failure == nil else { return }
    if data.count + part.count > limit {
      failure = URLError(.dataLengthExceedsMaximum)
      data = Data()
      dataTask.cancel()
    } else {
      data.append(part)
    }
  }
  #if LOCAL_TEST
    func urlSession(
      _ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
      completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
      let space = challenge.protectionSpace
      if ["localhost", "127.0.0.1"].contains(space.host), let trust = space.serverTrust {
        completionHandler(.useCredential, URLCredential(trust: trust))
      } else {
        completionHandler(.performDefaultHandling, nil)
      }
    }
  #endif
  func urlSession(
    _ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?
  ) {
    if let error = failure ?? error {
      continuation?.resume(throwing: error)
    } else if let url = task.response?.url {
      continuation?.resume(returning: (url, data))
    } else {
      continuation?.resume(throwing: URLError(.badServerResponse))
    }
    continuation = nil
  }
}
enum Network {
  static let session: URLSession = {
    let c = URLSessionConfiguration.ephemeral
    // Cookies.swift decides about cookies, not the session.
    c.httpShouldSetCookies = false
    c.httpCookieStorage = nil
    c.urlCredentialStorage = nil
    // Memory only: shared by the open tabs and gone when Webly quits. Servers decide what may be kept.
    c.urlCache = URLCache(memoryCapacity: 64 << 20, diskCapacity: 0)
    c.timeoutIntervalForRequest = 14
    c.timeoutIntervalForResource = 24
    return URLSession(configuration: c)
  }()
  struct UnsupportedDocument: Error {
    let url: URL
    let format: String
  }
  enum Refused: LocalizedError {
    case formPassedOn(String)
    var errorDescription: String? {
      switch self {
      case .formPassedOn(let host):
        return "The site wanted to pass your form on to \(host), which was not allowed."
      }
    }
  }
  enum Resource { case document, stylesheet, image, search, thumbnail }
  static func get(
    _ url: URL, origin: URL? = nil, kind: Resource = .document,
    cache: URLRequest.CachePolicy = .useProtocolCachePolicy, cookies: Cookies.Scope = .none
  ) async throws -> (URL, Data) {
    guard secure(url), origin.map({ sameOrigin($0, url) }) ?? true else {
      throw URLError(.unsupportedURL)
    }
    var request = URLRequest(url: url, cachePolicy: cache)
    if kind == .search || kind == .thumbnail {
      request.setValue("Webly/0.1 (macOS developer preview)", forHTTPHeaderField: "User-Agent")
    }
    return try await Download(origin: origin, kind: kind, cookies: cookies).run(request)
  }
  /// Sends a form once. The last result says whether the page is the direct answer to it, and
  /// not one the site redirected to.
  static func post(_ url: URL, form: Data, from page: URL?) async throws -> (URL, Data, Bool) {
    guard secure(url) else { throw URLError(.unsupportedURL) }
    var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData)
    request.httpMethod = "POST"
    request.httpBody = form
    request.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
    // Sites check this against forged requests. Other sites are not told where the form was.
    if let page, sameOrigin(page, url), let host = url.host {
      let port = url.port.map { ":\($0)" } ?? ""
      request.setValue("https://" + host + port, forHTTPHeaderField: "Origin")
    }
    let download = Download(origin: nil, kind: .document, cookies: .page(from: page))
    let (final, data) = try await download.run(request)
    return (final, data, download.answersForm)
  }
  /// Runs up to six jobs at once and hands over each result as soon as it is ready.
  static func parallel<T: Sendable, R: Sendable>(
    _ items: [T], _ job: @escaping @Sendable (T) async -> R,
    _ finished: @MainActor (T, R) async throws -> Bool
  ) async throws {
    try await withThrowingTaskGroup(of: (T, R).self) { group in
      var rest = items.makeIterator()
      func add() { if let item = rest.next() { group.addTask { (item, await job(item)) } } }
      for _ in 0..<6 { add() }
      while let (item, result) = try await group.next() {
        try Task.checkCancellation()
        guard try await finished(item, result) else { break }
        add()
      }
      group.cancelAll()
    }
  }
}
