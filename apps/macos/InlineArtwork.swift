import AppKit

// A small, local-only adapter for the static icon markup already produced by
// Webly. Rebuild a geometry-only SVG before asking AppKit to rasterize it.
// Never pass author XML, CSS, references or declarations through to AppKit.
private final class IconGeometry: NSObject, XMLParserDelegate {
  private let shapes: Set<String> = [
    "g", "circle", "ellipse", "path", "polygon", "polyline", "line", "rect",
  ]
  private let geometry: Set<String> = [
    "cx", "cy", "r", "rx", "ry", "x", "y", "x1", "y1", "x2", "y2", "width", "height",
    "d", "points", "transform", "stroke-linecap", "stroke-linejoin", "fill-rule",
  ]
  private let paints: Set<String> = [
    "fill", "stroke", "stroke-width", "color", "opacity", "fill-opacity", "stroke-opacity",
  ]
  private var depth = 0
  private var nodes = 0
  private var result = ""
  private var color: String = "black"
  private let width: Int
  private let height: Int
  init(_ w: Int, _ h: Int) {
    width = w
    height = h
  }

  func decode(_ source: String) -> Data? {
    let prefix = "data:image/svg+xml;utf8,"
    guard source.utf8.count <= 12288, source.hasPrefix(prefix + "<svg"),
      let raw = String(source.dropFirst(prefix.count)).removingPercentEncoding,
      !raw.contains("<!"), !raw.contains("<?"), !raw.contains("&")
    else { return nil }
    let parser = XMLParser(data: Data(raw.utf8))
    parser.shouldResolveExternalEntities = false
    parser.delegate = self
    guard parser.parse(), depth == 0, nodes > 1 else { return nil }
    return Data(result.utf8)
  }

  func parser(
    _ parser: XMLParser, didStartElement name: String, namespaceURI: String?,
    qualifiedName: String?, attributes attrs: [String: String]
  ) {
    nodes += 1
    guard nodes <= 128, depth < 16, depth == 0 ? name == "svg" : shapes.contains(name)
    else { parser.abortParsing(); return }
    var fields = attrs
    for declaration in (attrs["style"] ?? "").split(separator: ";") {
      let kv = declaration.split(separator: ":", maxSplits: 1)
      if kv.count == 2 {
        let key = kv[0].trimmingCharacters(in: .whitespaces)
        if paints.contains(key) { fields[key] = kv[1].trimmingCharacters(in: .whitespaces) }
      }
    }
    result += "<\(name)"
    if depth == 0 {
      guard let box = fields["viewBox"] ?? fields["viewbox"],
        box.range(of: #"^[0-9.eE ,+\-]+$"#, options: .regularExpression) != nil
      else { parser.abortParsing(); return }
      result += " xmlns=\"http://www.w3.org/2000/svg\" width=\"\(width)\" height=\"\(height)\" viewBox=\"\(box)\""
      if let c = fields["color"], c.range(of: #"^#[a-fA-F0-9]{6}$"#, options: .regularExpression) != nil {
        color = c
      }
    }
    for (key,value) in fields {
      if depth == 0 && (key == "width" || key == "height") { continue }
      guard geometry.contains(key) || paints.contains(key) else { continue }
      let v = value.lowercased() == "currentcolor" ? color : value
      guard !v.lowercased().contains("url"),
        v.range(of: #"^[a-zA-Z0-9#.,% ()+\-]+$"#, options: .regularExpression) != nil
      else { parser.abortParsing(); return }
      result += " \(key)=\"\(v)\""
    }
    result += ">"
    depth += 1
  }

  func parser(
    _ parser: XMLParser, didEndElement name: String, namespaceURI: String?, qualifiedName: String?
  ) {
    result += "</\(name)>"
    depth -= 1
  }
}

@MainActor func inlineArtwork(_ key: String, width: Int, height: Int) -> CGImage? {
  guard (1...512).contains(width), (1...512).contains(height),
    let data = IconGeometry(width, height).decode(key), let image = NSImage(data: data)
  else { return nil }
  var rect = CGRect(x: 0, y: 0, width: width, height: height)
  return image.cgImage(forProposedRect: &rect, context: nil, hints: nil)
}
