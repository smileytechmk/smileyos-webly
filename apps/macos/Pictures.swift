import CoreGraphics
import Foundation

/// Straight red, green, blue and alpha.
struct Picture: Sendable {
  let width: Int, height: Int
  let rgba: Data
  var cgImage: CGImage? {
    CGDataProvider(data: rgba as CFData).flatMap {
      CGImage(
        width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
        space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue), provider: $0,
        decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }
  }
}

/// The pictures of one page, decoded in a process that has no access to the computer
/// (apps/macos/pictures). It starts with the first picture and ends with `close`.
@MainActor final class Pictures {
  private var process: Renderer?
  private var starts = 0
  private var closed = false
  private var last: Task<Picture?, Never>?
  #if LOCAL_TEST
    static var started = 0
  #endif

  func decode(_ data: Data) async -> Picture? { await ask(["op": "picture"], data) }
  func icon(_ key: String, width: Int, height: Int) async -> Picture? {
    await ask(["op": "icon", "w": width, "h": height], Data(key.utf8))
  }
  func close() {
    closed = true
    process?.stop()
    process = nil
  }

  /// One at a time, so that a picture which stops the process takes no other with it.
  private func ask(_ q: Fields, _ body: Data) async -> Picture? {
    let previous = last
    let task = Task { @MainActor () -> Picture? in
      _ = await previous?.value
      return await self.run(q, body)
    }
    last = task
    return await task.value
  }
  private func run(_ q: Fields, _ body: Data) async -> Picture? {
    guard !closed else { return nil }
    if process?.isRunning != true {
      // A page full of pictures that stop it must not keep the computer busy.
      guard starts < 4 else { return nil }
      starts += 1
      process = try? Renderer("webly-pictures")
      #if LOCAL_TEST
        Self.started += 1
      #endif
    }
    guard let r = try? await process?.request(q, body, seconds: 8) else {
      // It may still count as running for a moment. The next picture needs another one.
      process?.stop()
      process = nil
      return nil
    }
    guard
      let w = r.info["w"] as? Int, let h = r.info["h"] as? Int,
      (1...1024).contains(w), (1...1024).contains(h), r.payload.count == w * h * 4
    else { return nil }
    return Picture(width: w, height: h, rgba: r.payload)
  }
}
