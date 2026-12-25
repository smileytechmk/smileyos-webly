import AppKit
import UniformTypeIdentifiers

final class StartPage: NSView {
  weak var tab: Tab?
  let search = NSTextField()
  let sections = NSSegmentedControl(
    labels: ["Recent", "Most visited", "Pinned", "Explore"],
    trackingMode: .selectOne, target: nil, action: nil)
  private let modes = NSSegmentedControl(
    labels: ["Wikipedia", "Pictures", "Web"],
    trackingMode: .selectOne, target: nil, action: nil)
  private let sources: [Place] = [.wikipedia, .pictures, .web]
  private let logo = NSImageView()
  private let heading = NSTextField(labelWithString: "")
  private let box = NSBox()
  private let glass = NSImageView()
  private let empty = NSTextField(labelWithString: "")
  private let more = NSButton()
  private let submit = NSButton()
  private var chips: [NSButton] = []
  private(set) var cards: [PageCard] = []
  private(set) var place: Place = .home
  private var results: [Link] = []
  private var thumbnails: Task<Void, Never>?
  override var isFlipped: Bool { true }
  private var onHome: Bool { place == .home }
  private var isSearch: Bool { place == .wikipedia || place == .pictures || place == .web }
  private var exploring: Bool { onHome && sections.selectedSegment == 3 }

  func install(_ tab: Tab) {
    self.tab = tab
    logo.image = artwork("Start")
    logo.imageScaling = .scaleProportionallyUpOrDown
    heading.alignment = .center
    heading.lineBreakMode = .byTruncatingTail
    box.boxType = .custom
    box.fillColor = .textBackgroundColor
    box.borderWidth = 1
    box.borderColor = .separatorColor
    box.cornerRadius = 20
    glass.image = NSImage(systemSymbolName: "magnifyingglass", accessibilityDescription: nil)
    glass.symbolConfiguration = .init(pointSize: 19, weight: .medium)
    glass.contentTintColor = .secondaryLabelColor
    search.font = .systemFont(ofSize: 17)
    search.usesSingleLineMode = true
    search.cell?.isScrollable = true
    search.isBordered = false
    search.drawsBackground = false
    search.focusRingType = .none
    search.target = self
    search.action = #selector(runSearch)
    search.delegate = self
    box.addGestureRecognizer(NSClickGestureRecognizer(target: self, action: #selector(modeChanged)))
    glass.addGestureRecognizer(
      NSClickGestureRecognizer(target: self, action: #selector(modeChanged)))
    submit.image = NSImage(
      systemSymbolName: "arrow.right.circle.fill", accessibilityDescription: "Search")
    submit.symbolConfiguration = .init(pointSize: 22, weight: .semibold)
    submit.toolTip = "Search"
    submit.imagePosition = .imageOnly
    submit.isBordered = false
    submit.contentTintColor = .weblyTeal
    submit.target = self
    submit.action = #selector(runSearch)
    more.isBordered = false
    more.contentTintColor = .controlAccentColor
    more.target = self
    more.action = #selector(showList)
    empty.textColor = .secondaryLabelColor
    empty.alignment = .center
    empty.lineBreakMode = .byTruncatingTail
    for v in [logo, heading, box, glass, search, submit, modes, sections, empty, more] as [NSView] {
      addSubview(v)
    }
    func configure(_ control: NSSegmentedControl, symbols: [String], action: Selector) {
      control.target = self
      control.action = action
      control.segmentStyle = .rounded
      control.controlSize = .large
      for (i, symbol) in symbols.enumerated() {
        let label = control.label(forSegment: i) ?? ""
        control.setToolTip(label, forSegment: i)
        control.setImage(
          NSImage(systemSymbolName: symbol, accessibilityDescription: label), forSegment: i)
      }
    }
    configure(modes, symbols: ["book", "photo", "globe"], action: #selector(modeChanged))
    configure(
      sections, symbols: ["clock", "star", "bookmark", "globe"], action: #selector(refresh))
    modes.setAccessibilityLabel("Search provider")
    sections.setAccessibilityLabel("Start page section")
    modes.selectedSegment = 0
    for (i, text) in ["tallest animal", "volcanoes", "solar system", "Ohrid Lake"].enumerated() {
      let b = SurfaceButton(title: text, target: self, action: #selector(idea(_:)))
      b.image = NSImage(
        systemSymbolName: i == 1 ? "photo" : "magnifyingglass", accessibilityDescription: nil)
      b.tag = i
      b.imagePosition = .imageLeading
      b.isBordered = false
      b.bezelStyle = .regularSquare
      b.font = .systemFont(ofSize: 13, weight: .medium)
      b.contentTintColor = .secondaryLabelColor
      b.toolTip = i == 1 ? "Search pictures" : "Search Wikipedia"
      chips.append(b)
      addSubview(b)
    }
  }

  @objc private func modeChanged() {
    let hints = ["Search Wikipedia", "Search pictures", "Search the web or enter an address"]
    let hint = hints[modes.selectedSegment]
    search.placeholderString = hint
    search.setAccessibilityLabel(hint)
    window?.makeFirstResponder(search)
  }
  @objc private func idea(_ button: NSButton) {
    tab?.navigate((button.tag == 1 ? Place.pictures : Place.wikipedia).location(button.title))
  }
  @objc func runSearch() {
    let term = search.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !term.isEmpty else {
      window?.makeFirstResponder(search)
      return
    }
    guard term.utf8.count <= 1024 else {
      tab?.status.stringValue = "Please shorten your search."
      return
    }
    let source = sources[modes.selectedSegment]
    if source == .web {
      tab?.navigate(term, typed: true)
    } else {
      tab?.navigate(source.location(term))
    }
  }

  @objc private func openCard(_ card: PageCard) {
    guard card.picture, let image = card.thumbnail, let window else {
      tab?.navigate(card.destination)
      return
    }
    let preview = NSAlert()
    preview.messageText = String(card.title.prefix(100))
    preview.informativeText =
      "Wikimedia Commons · Open the source for the author, license and full-size file."
    let view = NSImageView(
      frame: NSRect(
        x: 0, y: 0, width: min(500, window.frame.width - 100),
        height: min(340, window.frame.height * 0.42)))
    view.image = image
    view.imageScaling = .scaleProportionallyUpOrDown
    view.setAccessibilityLabel(card.title)
    preview.accessoryView = view
    preview.addButton(withTitle: "Open Source")
    preview.addButton(withTitle: "Save Preview…")
    preview.addButton(withTitle: "Close").keyEquivalent = "\u{1b}"
    preview.beginSheetModal(for: window) { [weak self] response in
      if response == .alertFirstButtonReturn { self?.tab?.navigate(card.destination) }
      if response == .alertSecondButtonReturn { self?.savePreview(image) }
    }
  }

  static func previewPNG(_ image: NSImage) -> Data? {
    guard let cg = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return nil }
    return NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])
  }

  private func savePreview(_ image: NSImage) {
    guard let window, let data = Self.previewPNG(image) else { return }
    let panel = NSSavePanel()
    panel.allowedContentTypes = [.png]
    panel.nameFieldStringValue = "Webly Picture.png"
    panel.beginSheetModal(for: window) { [weak self] response in
      guard response == .OK, let url = panel.url else { return }
      do {
        try data.write(to: url, options: .atomic)
        self?.tab?.status.stringValue = "Saved " + url.lastPathComponent
      } catch { self?.tab?.status.stringValue = error.localizedDescription }
    }
  }
  @objc private func showList() {
    if place == .history {
      app.visits = Visits()
      app.updateLibraries()
    } else {
      tab?.navigate((sections.selectedSegment == 2 ? Place.pins : Place.history).location())
    }
  }

  func cancelThumbnails() {
    thumbnails?.cancel()
    thumbnails = nil
  }
  func show(_ destination: Place, term: String, links: [Link]) {
    cancelThumbnails()
    place = destination
    results = links
    search.stringValue = term
    modes.selectedSegment = sources.firstIndex(of: destination) ?? 0
    sections.selectedSegment = app.visits.items.isEmpty ? 3 : 0
    heading.stringValue =
      onHome
      ? "What do you want to learn today?"
      : (place == .pictures
        ? "Pictures from Wikimedia Commons"
        : place == .web ? "Search the web with DuckDuckGo" : place.title)
    logo.isHidden = !onHome
    for v in [box, search, submit, modes, glass] as [NSView] { v.isHidden = !onHome && !isSearch }
    sections.isHidden = !onHome
    for chip in chips { chip.isHidden = !onHome }
    if onHome || isSearch { modeChanged() }
    refresh()
    layoutSubtreeIfNeeded()
    scroll(.zero)
    if isSearch && !term.isEmpty { window?.makeFirstResponder(enclosingScrollView) }
    if destination == .pictures { loadPictures() }
  }

  private func loadPictures() {
    let tiles = zip(results, cards).compactMap { link, card in link.thumbnail.map { ($0, card) } }
    thumbnails = Task { @MainActor in
      let decoder = Pictures()
      defer { decoder.close() }
      for (url, card) in tiles {
        if Task.isCancelled { return }
        guard let data = try? await Learning.thumbnail(url),
          let image = await decoder.decode(data)?.cgImage, !Task.isCancelled
        else { continue }
        card.thumbnail = NSImage(cgImage: image, size: .zero)
      }
    }
  }

  @objc func refresh() {
    guard let tab else { return }
    for card in cards { card.removeFromSuperview() }
    cards.removeAll()
    more.isHidden = true
    empty.stringValue = ""
    var links: [Link] = []
    if exploring {
      for (name, color) in [
        ("Space", 0x7c3aed), ("Animals", 0x2e9e5b), ("Countries", 0x2f6fe0),
        ("Oceans", 0x3ab0b8), ("Science", 0xe23e6b), ("History", 0xf78622),
      ] {
        let tile = addCard(Link(url: Place.wikipedia.location(name), title: name))
        tile.accent = NSColor(rgb: color)
        tile.image = artwork(name)
        tile.toolTip = "Search Wikipedia for \(name)"
      }
    } else if isSearch {
      links = results
      if links.isEmpty {
        empty.stringValue =
          search.stringValue.isEmpty
          ? "Enter a topic to start searching." : "No results. Try another search."
      }
    } else {
      let pinned = place == .pins || (onHome && sections.selectedSegment == 2)
      if pinned {
        links = tab.bookmarks.reversed().map { url in
          app.visits.items.first { $0.url == url }
            ?? Link(url: url, title: URL(string: url)?.host ?? url, detail: url)
        }
        if links.isEmpty { empty.stringValue = "Press ⌘D on a page to pin it here." }
      } else {
        links = onHome ? app.visits.unique(ranked: sections.selectedSegment == 1) : app.visits.items
        if links.isEmpty { empty.stringValue = "Pages you open this session will appear here." }
      }
      if onHome { links = Array(links.prefix(8)) }
      more.title = onHome ? "All" : "Clear list"
      more.toolTip =
        onHome
        ? (pinned ? "Show all pins" : "Show history")
        : "Clear this list and visit counts. Back and Forward still work."
      more.isHidden = links.isEmpty || place == .pins
    }
    for link in links { addCard(link).picture = place == .pictures }
    empty.isHidden = empty.stringValue.isEmpty
    needsLayout = true
  }

  private func addCard(_ link: Link) -> PageCard {
    let b = PageCard(title: link.title, target: self, action: #selector(openCard(_:)))
    b.isBordered = false
    b.destination = link.url
    b.detail = link.detail
    b.toolTip = link.url
    b.setAccessibilityLabel(link.title + " " + link.detail)
    addSubview(b)
    cards.append(b)
    return b
  }

  override func layout() {
    super.layout()
    let w = bounds.width
    guard w > 0 else { return }
    let width = max(1, min(860, w - (w < 720 ? 36 : 80)))
    let x = floor((w - width) / 2)
    let mid = floor(w / 2)
    let narrow = width < 640
    var y: CGFloat = (enclosingScrollView?.bounds.height ?? 0) > 720 ? 60 : 28
    if onHome {
      logo.frame = NSRect(x: mid - 32, y: y, width: 64, height: 64)
      y += 80
    }
    heading.font = .boldSystemFont(ofSize: narrow ? 22 : 26)
    heading.frame = NSRect(x: x, y: y, width: width, height: 34)
    y += 52
    if onHome || isSearch {
      for (n, source) in sources.enumerated() {
        let text = narrow ? "" : source.title
        if modes.label(forSegment: n) != text { modes.setLabel(text, forSegment: n) }
      }
      modes.sizeToFit()
      box.frame = NSRect(x: x, y: y, width: width, height: 58)
      glass.frame = NSRect(x: x + 16, y: y + 16, width: 24, height: 26)
      modes.frame.origin = NSPoint(
        x: x + width - 10 - modes.frame.width, y: y + floor((58 - modes.frame.height) / 2))
      submit.frame = NSRect(x: modes.frame.minX - 42, y: y + 10, width: 36, height: 38)
      search.frame = NSRect(
        x: x + 50, y: y + 18, width: max(60, submit.frame.minX - x - 52), height: 23)
      y += 80
    }
    if onHome {
      let cols = width < 534 ? 2 : 4
      for row in 0..<(4 / cols) {
        let group = chips[(row * cols)..<((row + 1) * cols)]
        let widths = group.map {
          ceil(($0.title as NSString).size(withAttributes: [.font: $0.font!]).width) + 44
        }
        var left = mid - floor((widths.reduce(0, +) + CGFloat(cols - 1) * 8) / 2)
        for (chip, chipWidth) in zip(group, widths) {
          chip.frame = NSRect(x: left, y: y + CGFloat(row) * 35, width: chipWidth, height: 32)
          left += chipWidth + 8
        }
      }
      y += (cols == 2 ? 101 : 72)
      for (i, label) in ["Recent", "Most visited", "Pinned", "Explore"].enumerated() {
        let value = narrow ? "" : label
        if sections.label(forSegment: i) != value { sections.setLabel(value, forSegment: i) }
      }
      sections.sizeToFit()
      sections.frame.origin = NSPoint(x: mid - floor(sections.frame.width / 2), y: y)
      more.frame = NSRect(x: x + width - 50, y: y, width: 50, height: sections.frame.height)
      y += sections.frame.height + 18
    } else {
      more.frame = NSRect(x: x + width - 92, y: y - 54, width: 92, height: 32)
    }
    empty.frame = NSRect(x: x, y: y + 12, width: width, height: 26)
    let columns =
      exploring
      ? (narrow ? 3 : 6) : onHome ? (narrow ? 2 : 4) : place == .pictures ? (narrow ? 2 : 3) : 1
    let colWidth = (width + 10) / CGFloat(columns)
    let height: CGFloat = exploring ? 84 : place == .pictures ? 188 : 62
    for (i, card) in cards.enumerated() {
      let left = x + CGFloat(i % columns) * colWidth
      card.frame = NSRect(
        x: left.rounded(), y: y + CGFloat(i / columns) * (height + 10),
        width: (left + colWidth).rounded() - left.rounded() - 10, height: height)
    }
    let bottom = (cards.last?.frame.maxY ?? empty.frame.maxY) + 32
    if frame.height != bottom { setFrameSize(NSSize(width: w, height: bottom)) }
  }
}

extension StartPage: NSTextFieldDelegate {
  func controlTextDidBeginEditing(_ obj: Notification) { box.borderColor = .weblyTeal }
  func controlTextDidEndEditing(_ obj: Notification) { box.borderColor = .separatorColor }
}
