import AppKit
import Carbon.HIToolbox

final class Canvas: NSView {
  struct Hit {
    let rect: NSRect
    let link: String?
  }
  weak var tab: Tab?
  private(set) var page: CGImage?
  /// Size of the page on screen in CSS pixels. The bitmap is larger on dense displays.
  private(set) var pageSize = NSSize(width: 1, height: 1)
  private(set) var hits: [Hit] = []
  private(set) var highlights: [NSRect] = []
  private(set) var selected = false
  private(set) var scroll = 0
  /// The page field that takes the keys, and the text an input method is composing in it.
  private(set) var field: PageField?
  var marked: NSRange?
  #if LOCAL_TEST
    var testChoice: Int?
  #endif
  private var anchor: NSPoint?
  private var dragged = false
  private var clicks = 0
  private var lastPointer: NSPoint?
  private var dragUpdate: Task<Void, Never>?
  private var tracking: NSTrackingArea?
  private var previousStatus: String?
  override var acceptsFirstResponder: Bool { true }

  func reset() {
    page = nil
    field = nil
    marked = nil
    hits = []
    highlights = []
    selected = false
    endGesture()
    guardKeys()
    needsDisplay = true
  }

  /// While a password is typed, macOS keeps the keys from other programs.
  private var guarding = false
  func guardKeys() {
    let wanted =
      field?.secret == true && window?.isKeyWindow == true && window?.firstResponder === self
    guard wanted != guarding else { return }
    guarding = wanted
    if wanted { EnableSecureEventInput() } else { DisableSecureEventInput() }
  }
  override func becomeFirstResponder() -> Bool {
    defer { DispatchQueue.main.async { [weak self] in self?.guardKeys() } }
    return super.becomeFirstResponder()
  }
  override func resignFirstResponder() -> Bool {
    defer { DispatchQueue.main.async { [weak self] in self?.guardKeys() } }
    return super.resignFirstResponder()
  }

  func update(_ info: Fields, image: CGImage? = nil, size: NSSize = .zero) {
    if let image {
      page = image
      pageSize = size
      scroll = info["scroll"] as? Int ?? 0
      field = PageField(info["field"])
      if field == nil && marked != nil {
        marked = nil
        inputContext?.discardMarkedText()
      }
      guardKeys()
      hits = (info["hits"] as? [[Any]] ?? []).compactMap { row in
        guard row.count == 5, let x = row[0] as? Int, let y = row[1] as? Int,
          let w = row[2] as? Int, let h = row[3] as? Int
        else { return nil }
        let url = (row[4] as? String).flatMap { try? WebSearch.destination($0) }
        return Hit(rect: NSRect(x: x, y: y, width: w, height: h), link: url)
      }
      window?.invalidateCursorRects(for: self)
    }
    if let flag = info["selected"] as? Bool {
      selected = flag
      highlights = (info["highlights"] as? [[Int]] ?? []).compactMap {
        guard $0.count == 4 else { return nil }
        return NSRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3])
      }
    }
    needsDisplay = true
  }

  // The software renderer is top-down and may have limited either dimension.
  // Use the image that is actually displayed, including during live resize.
  func viewRect(_ r: NSRect) -> NSRect {
    guard page != nil else { return .zero }
    let sx = bounds.width / pageSize.width
    let sy = bounds.height / pageSize.height
    return NSRect(
      x: r.minX * sx, y: bounds.height - r.maxY * sy, width: r.width * sx, height: r.height * sy)
  }
  private func point(_ event: NSEvent) -> NSPoint {
    let p = convert(event.locationInWindow, from: nil)
    guard page != nil else { return .zero }
    return NSPoint(
      x: p.x * pageSize.width / max(1, bounds.width),
      y: (bounds.height - p.y) * pageSize.height / max(1, bounds.height))
  }
  override func draw(_ dirtyRect: NSRect) {
    // Invalidation may extend outside the page. Keep the toolbar visible.
    NSColor.textBackgroundColor.setFill()
    bounds.intersection(dirtyRect).fill()
    if let page { NSGraphicsContext.current?.cgContext.draw(page, in: bounds) }
    NSColor.selectedTextBackgroundColor.withAlphaComponent(0.56).setFill()
    for rect in highlights { viewRect(rect).intersection(bounds).fill() }
  }
  // Moved to a display with another density: paint again for it.
  override func viewDidChangeBackingProperties() {
    super.viewDidChangeBackingProperties()
    if page != nil { tab?.command("draw") }
  }
  override func resetCursorRects() {
    for hit in hits {
      addCursorRect(viewRect(hit.rect), cursor: hit.link == nil ? .iBeam : .pointingHand)
    }
  }
  override func updateTrackingAreas() {
    super.updateTrackingAreas()
    if let tracking { removeTrackingArea(tracking) }
    let area = NSTrackingArea(
      rect: .zero,
      options: [.inVisibleRect, .activeInKeyWindow, .mouseMoved, .mouseEnteredAndExited],
      owner: self, userInfo: nil)
    addTrackingArea(area)
    tracking = area
  }
  private func link(_ p: NSPoint) -> String? { hits.last { $0.rect.contains(p) }?.link }
  override func mouseMoved(with event: NSEvent) {
    if let href = link(point(event)) {
      if previousStatus == nil { previousStatus = tab?.status.stringValue }
      tab?.status.stringValue = href
    } else {
      endHover()
    }
  }
  override func mouseExited(with event: NSEvent) { endHover() }
  func endHover() {
    if let previousStatus { tab?.status.stringValue = previousStatus }
    previousStatus = nil
  }

  func endGesture() {
    dragUpdate?.cancel()
    dragUpdate = nil
    anchor = nil
    lastPointer = nil
    dragged = false
    endHover()
  }
  override func mouseDown(with event: NSEvent) {
    window?.makeFirstResponder(self)
    if marked != nil {
      inputContext?.discardMarkedText()
      unmarkText()
    }
    endGesture()
    let p = point(event)
    anchor = NSPoint(x: p.x, y: p.y + CGFloat(scroll))
    clicks = event.clickCount
    if clicks > 1 { extend(to: p) } else if selected { tab?.command("select", ["mode": "clear"]) }
  }
  private func extend(to p: NSPoint) {
    guard let anchor else { return }
    tab?.command(
      "select",
      ["x0": anchor.x, "y0": anchor.y, "x": p.x, "y": p.y + CGFloat(scroll), "clicks": clicks])
  }
  private func isDrag(_ p: NSPoint) -> Bool {
    guard let anchor else { return false }
    return dragged || abs(p.x - anchor.x) >= 3 || abs(p.y + CGFloat(scroll) - anchor.y) >= 3
  }
  override func mouseDragged(with event: NSEvent) {
    let p = point(event)
    guard isDrag(p) else { return }
    dragged = true
    lastPointer = p
    guard dragUpdate == nil else { return }
    // Coalesce trackpad events. Keep extending while the mouse is held past an edge.
    dragUpdate = Task { @MainActor [weak self] in
      while let self, let p = self.lastPointer, !Task.isCancelled {
        self.lastPointer = nil
        self.extend(to: p)
        let height = self.pageSize.height
        if p.y < 0 || p.y > height {
          self.tab?.wheel(p.y < 0 ? max(-40, p.y) : min(40, p.y - height))
          self.lastPointer = p
        }
        do { try await Task.sleep(nanoseconds: 24_000_000) } catch { return }
      }
      self?.dragUpdate = nil
    }
  }
  override func mouseUp(with event: NSEvent) {
    guard anchor != nil else { return }
    let p = point(event)
    defer { endGesture() }
    if isDrag(p) {
      extend(to: p)
      return
    }
    guard clicks == 1 else { return }
    if event.modifierFlags.contains(.command), let url = link(p) {
      app.open(window, address: url, from: URL(string: tab?.current ?? ""))
    } else {
      tab?.command("click", ["x": p.x, "y": p.y])
    }
  }

  @objc func copy(_ sender: Any?) {
    if field?.secret == true {
      tab?.status.stringValue = "Passwords can’t be copied."
    } else {
      tab?.command("copy")
    }
  }
  override func selectAll(_ sender: Any?) {
    if field != nil { edit("selectAll") } else { tab?.command("select", ["mode": "all"]) }
  }
  @objc private func copyLink(_ sender: NSMenuItem) {
    if let url = sender.representedObject as? String { tab?.writeClipboard(url) }
  }
  @objc private func openLink(_ sender: NSMenuItem) {
    if let url = sender.representedObject as? String {
      app.open(window, address: url, from: URL(string: tab?.current ?? ""))
    }
  }
  override func menu(for event: NSEvent) -> NSMenu? {
    window?.makeFirstResponder(self)
    let menu = NSMenu()
    if let url = link(point(event)) {
      for (title, action) in [
        ("Open Link in New Tab", #selector(openLink(_:))), ("Copy Link", #selector(copyLink(_:))),
      ] {
        let item = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
        item.target = self
        item.representedObject = url
      }
      menu.addItem(.separator())
    }
    if field != nil {
      menu.addItem(withTitle: "Cut", action: #selector(cut(_:)), keyEquivalent: "x").target = self
      menu.addItem(withTitle: "Paste", action: #selector(paste(_:)), keyEquivalent: "v").target =
        self
    }
    if field?.secret != true, selected || field?.selection.length ?? 0 > 0 {
      menu.addItem(withTitle: "Copy", action: #selector(copy(_:)), keyEquivalent: "c").target = self
    }
    menu.addItem(withTitle: "Select All", action: #selector(selectAll(_:)), keyEquivalent: "a")
      .target = self
    return menu
  }
  override func scrollWheel(with event: NSEvent) {
    endHover()
    tab?.wheel(-event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 1 : 32))
  }
  override func keyDown(with event: NSEvent) {
    if field != nil && !event.modifierFlags.contains(.command) || marked != nil {
      endHover()
      interpretKeyEvents([event])
      return
    }
    // Command with an arrow or Delete also edits. Menu commands never arrive here.
    if field != nil && [51, 117, 123, 124, 125, 126].contains(event.keyCode) {
      interpretKeyEvents([event])
      return
    }
    switch event.keyCode {
    case 48: edit(event.modifierFlags.contains(.shift) ? "backtab" : "tab")
    case 53: tab?.command("select", ["mode": "clear"])
    case 125: tab?.wheel(48)
    case 126: tab?.wheel(-48)
    case 121, 49: tab?.wheel(bounds.height * 0.85 * (event.modifierFlags.contains(.shift) ? -1 : 1))
    case 116: tab?.wheel(-bounds.height * 0.85)
    case 115: tab?.wheel(-CGFloat(scroll))
    case 119: tab?.wheel(CGFloat(Int32.max))
    default: super.keyDown(with: event)
    }
  }
}
