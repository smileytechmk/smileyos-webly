import CoreGraphics
import Foundation
import ImageIO

func secure(_ u: URL) -> Bool {
  u.scheme?.lowercased() == "https" && u.host != nil && u.user == nil && u.password == nil
}
func sameOrigin(_ a: URL, _ b: URL) -> Bool {
  secure(a) && secure(b) && a.host?.lowercased() == b.host?.lowercased()
    && (a.port ?? 443) == (b.port ?? 443)
}
private final class Redirects: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
  let origin: URL?
  init(_ origin: URL?) { self.origin = origin }
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) {
    guard let u = request.url, secure(u), origin.map({ sameOrigin($0, u) }) ?? true else {
      completionHandler(nil)
      return
    }
    completionHandler(request)
  }
}
enum Network {
  static let session: URLSession = {
    let c = URLSessionConfiguration.ephemeral
    c.httpShouldSetCookies = false
    c.httpCookieStorage = nil
    c.urlCredentialStorage = nil
    c.urlCache = nil
    c.timeoutIntervalForRequest = 14
    c.timeoutIntervalForResource = 24
    return URLSession(configuration: c)
  }()
  struct UnsupportedDocument: Error {
    let url: URL
    let format: String
  }
  enum Resource { case document, stylesheet, image, search, thumbnail }
  static func get(_ url: URL, origin: URL? = nil, kind: Resource = .document) async throws -> (
    URL, Data
  ) {
    guard secure(url), origin.map({ sameOrigin($0, url) }) ?? true else {
      throw URLError(.unsupportedURL)
    }
    var request = URLRequest(url: url)
    if kind == .search || kind == .thumbnail {
      request.setValue("Webly/0.1 (macOS developer preview)", forHTTPHeaderField: "User-Agent")
    }
    let (stream, response) = try await session.bytes(for: request, delegate: Redirects(origin))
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
        throw UnsupportedDocument(url: final, format: format)
      }
      throw URLError(.cannotDecodeContentData)
    }
    let max = origin == nil ? 8 << 20 : 2 << 20
    guard response.expectedContentLength <= max else { throw URLError(.dataLengthExceedsMaximum) }
    var data = Data()
    for try await byte in stream {
      if data.count >= max { throw URLError(.dataLengthExceedsMaximum) }
      if data.count % 16384 == 0 { try Task.checkCancellation() }
      data.append(byte)
    }
    return (final, data)
  }
  static func preview(_ data: Data) async -> CGImage? {
    guard let source = CGImageSourceCreateWithData(data as CFData, nil),
      let im = CGImageSourceCreateThumbnailAtIndex(
        source, 0,
        [
          kCGImageSourceCreateThumbnailFromImageAlways: true,
          kCGImageSourceThumbnailMaxPixelSize: 1024,
          kCGImageSourceCreateThumbnailWithTransform: true,
        ] as CFDictionary)
    else { return nil }
    return im
  }
  static func image(_ data: Data) async -> (Int, Int, Data)? {
    guard let im = await preview(data) else { return nil }
    return rgba(im)
  }
  static func rgba(_ im: CGImage) -> (Int, Int, Data)? {
    guard im.width <= 1024, im.height <= 1024 else { return nil }
    let w = im.width
    let h = im.height
    var bytes = Data(count: w * h * 4)
    let ok = bytes.withUnsafeMutableBytes { buf -> Bool in
      guard
        let c = CGContext(
          data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
          space: CGColorSpaceCreateDeviceRGB(),
          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
      else { return false }
      c.draw(im, in: CGRect(x: 0, y: 0, width: w, height: h))
      for i in stride(from: 0, to: buf.count, by: 4) {
        let a = Int(buf[i + 3])
        if a > 0 && a < 255 {
          for k in 0...2 { buf[i + k] = UInt8(clamping: Int(buf[i + k]) * 255 / a) }
        }
      }
      return true
    }
    return ok ? (w, h, bytes) : nil
  }
}
