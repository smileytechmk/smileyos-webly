import AppKit

extension NSColor {
  convenience init(rgb: Int) {
    self.init(
      srgbRed: CGFloat(rgb >> 16) / 255, green: CGFloat(rgb >> 8 & 255) / 255,
      blue: CGFloat(rgb & 255) / 255, alpha: 1)
  }
  static let weblyTeal = NSColor(rgb: 0x3ab0b8)
}

func artwork(_ name: String, _ type: String = "png") -> NSImage? {
  Bundle.main.url(forResource: name, withExtension: type).flatMap { NSImage(contentsOf: $0) }
}

final class BrowserSurface: NSView {
  override func draw(_ dirtyRect: NSRect) {
    NSColor.windowBackgroundColor.setFill()
    bounds.intersection(dirtyRect).fill()
    NSColor.separatorColor.setFill()
    NSRect(x: 0, y: 27, width: bounds.width, height: 1).fill()
  }
}

// Keep the native button's keyboard, mouse tracking and accessibility behavior.
class SurfaceButton: NSButton {
  var hover = false { didSet { needsDisplay = true } }
  private var tracking: NSTrackingArea?
  var selected = false {
    didSet {
      setAccessibilityValue(selected ? 1 : 0)
      needsDisplay = true
    }
  }
  override func updateTrackingAreas() {
    super.updateTrackingAreas()
    if let tracking { removeTrackingArea(tracking) }
    let area = NSTrackingArea(
      rect: .zero, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
      owner: self, userInfo: nil)
    addTrackingArea(area)
    tracking = area
  }
  override func mouseEntered(with event: NSEvent) { hover = true }
  override func mouseExited(with event: NSEvent) { hover = false }
  override func resetCursorRects() { addCursorRect(bounds, cursor: .pointingHand) }
  override var isFlipped: Bool { true }

  func fill(_ color: NSColor, radius: CGFloat, outlined: Bool = false) {
    let shape = NSBezierPath(
      roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: radius, yRadius: radius)
    color.setFill()
    shape.fill()
    if isHighlighted || hover {
      NSColor.white.withAlphaComponent(isHighlighted ? 0.22 : 0.10).setFill()
      shape.fill()
    }
    if outlined {
      (hover ? NSColor.weblyTeal : NSColor.separatorColor).setStroke()
      shape.stroke()
    }
  }
  override func draw(_ dirtyRect: NSRect) {
    if selected || hover || isHighlighted {
      fill(
        selected ? NSColor.weblyTeal.withAlphaComponent(0.24) : .quaternaryLabelColor, radius: 12)
    }
    super.draw(dirtyRect)
  }
}

final class Rail: NSView {
  private var buttons: [SurfaceButton] = []
  private let places: [Place] = [.home, .web, .wikipedia, .pictures, .pins, .history]
  private let divider = NSBox()
  weak var tab: Tab?
  override var isFlipped: Bool { true }

  func install(_ tab: Tab) {
    self.tab = tab
    divider.boxType = .separator
    addSubview(divider)
    let icons = ["house", "globe", "book", "photo", "bookmark", "clock", "arrow.down.circle"]
    let labels = [
      "Home", "Search the web", "Wikipedia", "Pictures", "Pinned pages", "History",
      "Open Downloads in Finder",
    ]
    for (n, icon) in icons.enumerated() {
      let b = SurfaceButton(title: "", target: self, action: #selector(choose(_:)))
      b.tag = n
      b.image = NSImage(systemSymbolName: icon, accessibilityDescription: labels[n])
      b.symbolConfiguration = .init(pointSize: 18, weight: .medium)
      b.isBordered = false
      b.bezelStyle = .regularSquare
      b.imagePosition = .imageOnly
      b.toolTip = labels[n]
      b.setAccessibilityLabel(labels[n])
      addSubview(b)
      buttons.append(b)
    }
    select(.home)
  }
  func select(_ place: Place) {
    for (b, destination) in zip(buttons, places) {
      b.selected = destination == place
      b.contentTintColor = b.selected ? .labelColor : .secondaryLabelColor
    }
  }
  @objc private func choose(_ button: NSButton) {
    guard button.tag < places.count else {
      if let url = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first {
        NSWorkspace.shared.open(url)
      }
      return
    }
    let place = places[button.tag]
    if place == .web { tab?.focus() } else { tab?.navigate(place.location()) }
  }
  override func layout() {
    super.layout()
    let step = min(46, floor((bounds.height - 24) / 7))
    let side = min(40, step - 2)
    for (n, b) in buttons.enumerated() {
      let y = 10 + CGFloat(n) * step + (n < 4 ? 0 : 10)
      b.frame = NSRect(x: floor((bounds.width - side) / 2), y: y, width: side, height: side)
    }
    divider.frame = NSRect(x: 16, y: step * 4 + 11, width: bounds.width - 32, height: 2)
  }
  override func draw(_ dirtyRect: NSRect) {
    NSColor.separatorColor.setFill()
    NSRect(x: bounds.maxX - 1, y: 0, width: 1, height: bounds.height).fill()
  }
}

final class PageCard: SurfaceButton {
  var accent: NSColor?
  var detail = ""
  var thumbnail: NSImage? { didSet { needsDisplay = true } }
  var picture = false
  var destination = ""
  private func label(
    _ text: String, at point: NSPoint, size: CGFloat, weight: NSFont.Weight, color: NSColor
  ) {
    let style = NSMutableParagraphStyle()
    style.lineBreakMode = .byTruncatingTail
    (text as NSString).draw(
      in: NSRect(x: point.x, y: point.y, width: bounds.width - 2 * point.x, height: size + 5),
      withAttributes: [
        .font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: color,
        .paragraphStyle: style,
      ])
  }
  override func draw(_ dirtyRect: NSRect) {
    if let accent {
      fill(accent, radius: 16)
      image?.draw(
        in: NSRect(x: bounds.width - 54, y: 9, width: 44, height: 44),
        from: .zero, operation: .sourceOver, fraction: 0.46, respectFlipped: true, hints: nil)
      label(
        title, at: NSPoint(x: 12, y: bounds.height - 29), size: 15, weight: .bold, color: .white)
      return
    }
    fill(.controlBackgroundColor, radius: 13, outlined: true)
    if picture {
      let area = NSRect(x: 8, y: 8, width: bounds.width - 16, height: bounds.height - 64)
      if let thumbnail {
        let scale = min(area.width / thumbnail.size.width, area.height / thumbnail.size.height)
        let w = thumbnail.size.width * scale
        let h = thumbnail.size.height * scale
        thumbnail.draw(
          in: NSRect(x: area.midX - w / 2, y: area.midY - h / 2, width: w, height: h),
          from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
      } else {
        NSImage(systemSymbolName: "photo", accessibilityDescription: nil)?.draw(
          in: NSRect(x: area.midX - 16, y: area.midY - 12, width: 32, height: 24), from: .zero,
          operation: .sourceOver, fraction: 0.6, respectFlipped: true, hints: nil)
      }
    }
    label(
      title, at: NSPoint(x: 14, y: bounds.height - 49), size: 14, weight: .semibold,
      color: .labelColor)
    label(
      detail, at: NSPoint(x: 14, y: bounds.height - 27), size: 12, weight: .regular,
      color: .secondaryLabelColor)
  }
}
