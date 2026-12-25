// Decodes pictures from the internet in a process of its own, one for each page. Picture formats
// are complex and broken files are a common way in, so this process gives up all access to the
// computer before it reads one. Same length-prefixed frames as webly-worker: a JSON header and a
// body each way. The answer to a picture that cannot be shown has no size and no body.
import AppKit
import ImageIO

// In libSystem. See crates/worker/src/sandbox.rs, which has the tests that try to break out.
@_silgen_name("sandbox_init") private func sandbox_init(
  _ profile: UnsafePointer<CChar>, _ flags: UInt64,
  _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32

/// What sites use. HEIC and AVIF are left out: macOS decodes them only with access to hardware
/// drivers, files and services, and returns a black picture without.
private let formats: Set<String> = [
  "public.jpeg", "public.png", "com.compuserve.gif", "org.webmproject.webp",
  "com.microsoft.bmp", "com.microsoft.ico",
]
private let longestSide = 1024
/// A small file can describe an enormous picture.
private let mostPixels = 100_000_000

private func picture(_ data: Data) -> CGImage? {
  guard let source = CGImageSourceCreateWithData(data as CFData, nil),
    let type = CGImageSourceGetType(source) as String?, formats.contains(type),
    let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
    let w = info[kCGImagePropertyPixelWidth] as? Int,
    let h = info[kCGImagePropertyPixelHeight] as? Int,
    w > 0, h > 0, w <= mostPixels, h <= mostPixels / w
  else { return nil }
  return CGImageSourceCreateThumbnailAtIndex(
    source, 0,
    [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceThumbnailMaxPixelSize: longestSide,
      kCGImageSourceCreateThumbnailWithTransform: true,
    ] as CFDictionary)
}
private func icon(_ key: String, width: Int, height: Int) -> CGImage? {
  guard (1...512).contains(width), (1...512).contains(height),
    let data = IconGeometry(width, height).decode(key), let image = NSImage(data: data)
  else { return nil }
  var rect = CGRect(x: 0, y: 0, width: width, height: height)
  return image.cgImage(forProposedRect: &rect, context: nil, hints: nil)
}
/// Red, green, blue and alpha, not multiplied.
private func rgba(_ im: CGImage) -> Data? {
  let (w, h) = (im.width, im.height)
  guard w <= longestSide, h <= longestSide else { return nil }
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
  return ok ? bytes : nil
}

private func stop(_ why: String) -> Never {
  FileHandle.standardError.write(Data(("webly-pictures: " + why + "\n").utf8))
  exit(1)
}
/// The system loads parts of its decoders on first use, which is not possible later. Use each
/// once, with pictures made here.
private func prepare() {
  guard
    let c = CGContext(
      data: nil, width: 8, height: 8, bitsPerComponent: 8, bytesPerRow: 32,
      space: CGColorSpaceCreateDeviceRGB(),
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue), let blank = c.makeImage()
  else { stop("cannot draw") }
  for type in ["public.png", "public.jpeg"] {
    let file = NSMutableData()
    guard let out = CGImageDestinationCreateWithData(file, type as CFString, 1, nil) else {
      stop("cannot make a picture")
    }
    CGImageDestinationAddImage(out, blank, nil)
    guard CGImageDestinationFinalize(out), picture(file as Data).flatMap(rgba) != nil else {
      stop("cannot decode")
    }
  }
  let shape = "<svg viewBox='0 0 8 8'><path d='M0 0L8 8L0 8Z' fill='red' opacity='.5'/></svg>"
  guard
    icon("data:image/svg+xml;utf8," + shape, width: 8, height: 8).flatMap(rgba) != nil
  else { stop("cannot draw icons") }
}

/// Ends the process when the app has closed the pipe.
private func read(_ n: Int) -> Data {
  var data = Data(count: n)
  data.withUnsafeMutableBytes { buffer in
    var done = 0
    while done < n {
      let got = Darwin.read(0, buffer.baseAddress! + done, n - done)
      if got < 0 && errno == EINTR { continue }
      guard got > 0 else { exit(0) }
      done += got
    }
  }
  return data
}
private func frame(_ limit: Int) -> Data {
  let n = read(4).withUnsafeBytes { Int(UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self))) }
  guard n <= limit else { stop("frame too large") }
  return n == 0 ? Data() : read(n)
}
private func send(_ data: Data) {
  var length = UInt32(data.count).littleEndian
  do {
    try FileHandle.standardOutput.write(contentsOf: Data(bytes: &length, count: 4))
    if !data.isEmpty { try FileHandle.standardOutput.write(contentsOf: data) }
  } catch { exit(0) }
}

signal(SIGPIPE, SIG_IGN)
prepare()
var problem: UnsafeMutablePointer<CChar>?
guard sandbox_init("(version 1)(deny default)", 0, &problem) == 0 else { stop("no sandbox") }
while true {
  autoreleasepool {
    let header = frame(65536)
    let body = frame(8 << 20)
    guard let q = try? JSONSerialization.jsonObject(with: header) as? [String: Any] else {
      stop("bad request")
    }
    let image: CGImage?
    if q["op"] as? String == "icon" {
      image = icon(
        String(decoding: body, as: UTF8.self), width: q["w"] as? Int ?? 0,
        height: q["h"] as? Int ?? 0)
    } else {
      image = picture(body)
    }
    if let image, let bytes = rgba(image) {
      send(Data(#"{"w":\#(image.width),"h":\#(image.height)}"#.utf8))
      send(bytes)
    } else {
      send(Data("{}".utf8))
      send(Data())
    }
  }
}
