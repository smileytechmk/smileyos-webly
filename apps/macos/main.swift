import AppKit

let home = "webly://home/"

final class Canvas: NSView {
  weak var tab: Tab?
  var page: CGImage? { didSet { needsDisplay = true } }
  override var acceptsFirstResponder: Bool { true }
  override func draw(_ dirtyRect: NSRect) {
    NSColor.textBackgroundColor.setFill()
    // AppKit may invalidate a region larger than the page. Painting the
    // entire dirty rect can cover sibling controls above the document.
    bounds.intersection(dirtyRect).fill()
    if let page { NSGraphicsContext.current?.cgContext.draw(page, in: bounds) }
  }
  override func mouseDown(with event: NSEvent) {
    window?.makeFirstResponder(self)
    let p = convert(event.locationInWindow, from: nil)
    tab?.command("click", ["x": p.x, "y": bounds.height - p.y])
  }
  override func scrollWheel(with event: NSEvent) {
    tab?.wheel(-event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 1 : 32))
  }
  override func keyDown(with event: NSEvent) {
    switch event.keyCode {
    case 125: tab?.wheel(48)
    case 126: tab?.wheel(-48)
    case 121, 49: tab?.wheel(bounds.height * 0.85)
    case 116: tab?.wheel(-bounds.height * 0.85)
    default: super.keyDown(with: event)
    }
  }
}

@MainActor final class Tab: NSObject, NSWindowDelegate {
  let window = NSWindow(
    contentRect: NSRect(x: 0, y: 0, width: 1040, height: 730),
    styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
  let canvas = Canvas(), address = NSTextField(), status = NSTextField(labelWithString: "")
  let back = NSButton(), forward = NSButton(), star = NSButton(), reload = NSButton()
  private var worker: Renderer?
  private var current = "", serial = 0, scroll: CGFloat = 0
  private var pending: Task<Void, Never>?
  private var resizeTask: Task<Void, Never>?
  private var drawing = false, ready = false
  private var query = "", index = 0
  var bookmarks: [String] {
    get { UserDefaults.standard.stringArray(forKey: "WeblyBookmarks") ?? [] }
    set { UserDefaults.standard.set(newValue, forKey: "WeblyBookmarks") }
  }
  @MainActor func show(after parent: NSWindow? = nil) {
    window.isReleasedWhenClosed = false
    window.tabbingIdentifier = "Webly"
    window.tabbingMode = .preferred
    window.title = "Webly"
    window.delegate = self
    window.minSize = NSSize(width: 560, height: 380)
    window.center()
    canvas.tab = self
    if #available(macOS 14.0, *) { canvas.clipsToBounds = true }
    // Pin the toolbar separately from the flexible page surface. No control
    // participates in stack-view detachment when the window gets narrow.
    let bar = NSView()
    let location = NSBox()
    location.boxType = .custom
    location.borderColor = .separatorColor
    location.borderWidth = 1
    location.cornerRadius = 16
    location.fillColor = .textBackgroundColor
    location.contentViewMargins = .zero
    let divider = NSBox()
    divider.boxType = .separator
    func attach(_ v: NSView, to parent: NSView) {
      v.translatesAutoresizingMaskIntoConstraints = false
      parent.addSubview(v)
    }
    func button(_ b: NSButton, _ id: String, _ label: String, _ action: Selector, in parent: NSView)
    {
      b.image = NSImage(systemSymbolName: id, accessibilityDescription: label)
      b.imagePosition = .imageOnly
      b.isBordered = false
      b.bezelStyle = .regularSquare
      b.symbolConfiguration = NSImage.SymbolConfiguration(pointSize: 16, weight: .medium)
      b.toolTip = label
      b.setAccessibilityLabel(label)
      b.target = self
      b.action = action
      attach(b, to: parent)
      NSLayoutConstraint.activate([
        b.heightAnchor.constraint(equalToConstant: 32),
        b.widthAnchor.constraint(equalToConstant: 32),
        b.centerYAnchor.constraint(equalTo: parent.centerYAnchor),
      ])
    }
    let startButton = NSButton()
    let library = NSButton()
    let plus = NSButton()
    let submit = NSButton()
    button(back, "chevron.left", "Back", #selector(previous), in: bar)
    button(forward, "chevron.right", "Forward", #selector(next), in: bar)
    button(reload, "arrow.clockwise", "Reload", #selector(refresh), in: bar)
    button(startButton, "house", "Start page", #selector(start), in: bar)
    attach(location, to: bar)
    let fieldArea = location.contentView!
    let globe = NSImageView()
    globe.image = NSImage(systemSymbolName: "globe", accessibilityDescription: "Address")
    globe.contentTintColor = .secondaryLabelColor
    attach(globe, to: fieldArea)
    address.placeholderString = "Search or enter an HTTPS address"
    address.isEditable = true
    address.isSelectable = true
    address.isBordered = false
    address.drawsBackground = false
    address.focusRingType = .none
    address.usesSingleLineMode = true
    address.font = .systemFont(ofSize: 14)
    address.lineBreakMode = .byTruncatingTail
    address.setAccessibilityLabel("Search or enter an address")
    address.target = self
    address.action = #selector(go)
    address.setContentHuggingPriority(.defaultLow, for: .horizontal)
    address.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    attach(address, to: fieldArea)
    button(submit, "arrow.right.circle.fill", "Go", #selector(go), in: fieldArea)
    submit.contentTintColor = .controlAccentColor
    button(star, "star", "Bookmark this page", #selector(bookmark), in: bar)
    button(library, "book", "Bookmarks", #selector(saved), in: bar)
    button(plus, "plus", "New tab", #selector(newTab), in: bar)
    attach(divider, to: bar)
    NSLayoutConstraint.activate([
      bar.heightAnchor.constraint(equalToConstant: 54),
      back.leadingAnchor.constraint(equalTo: bar.leadingAnchor, constant: 10),
      forward.leadingAnchor.constraint(equalTo: back.trailingAnchor),
      reload.leadingAnchor.constraint(equalTo: forward.trailingAnchor, constant: 4),
      startButton.leadingAnchor.constraint(equalTo: reload.trailingAnchor, constant: 4),
      location.leadingAnchor.constraint(equalTo: startButton.trailingAnchor, constant: 12),
      location.centerYAnchor.constraint(equalTo: bar.centerYAnchor),
      location.heightAnchor.constraint(equalToConstant: 36),
      globe.leadingAnchor.constraint(equalTo: fieldArea.leadingAnchor, constant: 12),
      globe.centerYAnchor.constraint(equalTo: fieldArea.centerYAnchor),
      globe.widthAnchor.constraint(equalToConstant: 18),
      globe.heightAnchor.constraint(equalToConstant: 18),
      address.leadingAnchor.constraint(equalTo: globe.trailingAnchor, constant: 7),
      address.centerYAnchor.constraint(equalTo: fieldArea.centerYAnchor),
      address.heightAnchor.constraint(equalToConstant: 20),
      address.trailingAnchor.constraint(equalTo: submit.leadingAnchor, constant: -2),
      submit.trailingAnchor.constraint(equalTo: fieldArea.trailingAnchor, constant: -3),
      star.leadingAnchor.constraint(equalTo: location.trailingAnchor, constant: 10),
      library.leadingAnchor.constraint(equalTo: star.trailingAnchor, constant: 4),
      plus.leadingAnchor.constraint(equalTo: library.trailingAnchor, constant: 4),
      plus.trailingAnchor.constraint(equalTo: bar.trailingAnchor, constant: -10),
      divider.bottomAnchor.constraint(equalTo: bar.bottomAnchor),
      divider.leadingAnchor.constraint(equalTo: bar.leadingAnchor),
      divider.trailingAnchor.constraint(equalTo: bar.trailingAnchor),
    ])
    back.isEnabled = false
    forward.isEnabled = false
    let root = window.contentView!
    status.textColor = .secondaryLabelColor
    status.font = .systemFont(ofSize: 11)
    status.lineBreakMode = .byTruncatingTail
    for v in [canvas, bar, status] as [NSView] {
      v.translatesAutoresizingMaskIntoConstraints = false
      root.addSubview(v)
    }
    NSLayoutConstraint.activate([
      bar.topAnchor.constraint(equalTo: root.topAnchor),
      bar.leftAnchor.constraint(equalTo: root.leftAnchor),
      bar.rightAnchor.constraint(equalTo: root.rightAnchor),
      canvas.topAnchor.constraint(equalTo: bar.bottomAnchor),
      canvas.leftAnchor.constraint(equalTo: root.leftAnchor),
      canvas.rightAnchor.constraint(equalTo: root.rightAnchor),
      status.topAnchor.constraint(equalTo: canvas.bottomAnchor, constant: 3),
      status.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -4),
      status.leftAnchor.constraint(equalTo: root.leftAnchor, constant: 12),
      status.rightAnchor.constraint(equalTo: root.rightAnchor, constant: -12),
      status.heightAnchor.constraint(equalToConstant: 16),
    ])
    parent?.addTabbedWindow(window, ordered: .above)
    window.makeKeyAndOrderFront(nil)
    if parent == nil && window.tabGroup?.isTabBarVisible != true { window.toggleTabBar(nil) }
    bindMenus()
    root.layoutSubtreeIfNeeded()
    navigate(home)
  }
  func windowDidBecomeKey(_ notification: Notification) { bindMenus() }
  func bindMenus() {
    for item in app.commands { item.target = self }
  }
  func windowWillClose(_ notification: Notification) {
    serial += 1
    pending?.cancel()
    resizeTask?.cancel()
    worker?.stop()
    worker = nil
    app.tabs.removeAll { $0 === self }
  }
  func windowDidResize(_ notification: Notification) {
    resizeTask?.cancel()
    resizeTask = Task { @MainActor [weak self] in
      do { try await Task.sleep(nanoseconds: 100_000_000) } catch { return }
      self?.command("draw")
    }
  }
  func updateStar() {
    star.image = NSImage(
      systemSymbolName: bookmarks.contains(current) ? "star.fill" : "star",
      accessibilityDescription: "Bookmark")
  }
  @objc func bookmark() {
    guard ready else { return }
    var items = bookmarks
    if let i = items.firstIndex(of: current) { items.remove(at: i) } else { items.append(current) }
    bookmarks = items
    updateStar()
  }
  @objc func saved() {
    let m = NSMenu()
    for link in bookmarks.reversed() {
      let i = m.addItem(withTitle: link, action: #selector(openSaved(_:)), keyEquivalent: "")
      i.target = self
    }
    if m.items.isEmpty { m.addItem(withTitle: "No bookmarks yet", action: nil, keyEquivalent: "") }
    m.popUp(positioning: nil, at: NSPoint(x: 0, y: 0), in: star)
  }
  @objc func openSaved(_ i: NSMenuItem) { navigate(i.title) }
  @objc func newTab() { app.open(window) }
  @objc func focus() {
    window.makeFirstResponder(address)
    address.selectText(nil)
  }
  @objc func previous() { if back.isEnabled { command("relative", ["by": -1]) } }
  @objc func next() { if forward.isEnabled { command("relative", ["by": 1]) } }
  @objc func start() { navigate(home) }
  @objc func refresh() { navigate(current.isEmpty ? home : current, by: 0) }
  @objc func go() {
    let value = address.stringValue
    window.makeFirstResponder(canvas)
    navigate(value, typed: true)
  }
  @objc func find() {
    let dialog = NSAlert()
    dialog.messageText = "Find in page"
    let field = NSSearchField(frame: NSRect(x: 0, y: 0, width: 300, height: 24))
    field.stringValue = query
    dialog.accessoryView = field
    dialog.addButton(withTitle: "Find")
    dialog.addButton(withTitle: "Cancel")
    dialog.window.initialFirstResponder = field
    if dialog.runModal() == .alertFirstButtonReturn {
      query = field.stringValue
      index = 0
      findNext()
    }
  }
  @objc func findNext() {
    command("find", ["url": query, "index": index])
    index += 1
  }
  var size: (Int, Int) {
    (min(4096, max(1, Int(canvas.bounds.width))), min(4096, max(1, Int(canvas.bounds.height))))
  }
  func wheel(_ dy: CGFloat) {
    guard ready else { return }
    scroll += dy
    if drawing || abs(scroll) < 1 { return }
    let delta = Int(scroll)
    scroll -= CGFloat(delta)
    drawing = true
    command("scroll", ["by": delta])
  }
  @MainActor func send(
    _ op: String, _ params: Fields = [:], _ data: Data = Data(), _ generation: Int
  ) async throws -> Fields {
    guard serial == generation, let worker else { throw CancellationError() }
    let (w, h) = size
    var q: Fields = ["op": op, "w": w, "h": h]
    q.merge(params) { _, new in new }
    let r = try await worker.request(q, data)
    guard serial == generation else { throw CancellationError() }
    if !r.pixels.isEmpty {
      guard r.pixels.count == w * h * 4, let provider = CGDataProvider(data: r.pixels as CFData),
        let image = CGImage(
          width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
          space: CGColorSpaceCreateDeviceRGB(),
          bitmapInfo: [
            .byteOrder32Little, CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue),
          ], provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
      else { throw CocoaError(.fileReadCorruptFile) }
      canvas.page = image
      let title = r.info["title"] as? String ?? ""
      window.title = title.isEmpty ? "Webly" : title
      back.isEnabled = r.info["back"] as? Bool ?? false
      forward.isEnabled = r.info["forward"] as? Bool ?? false
    }
    return r.info
  }
  func command(_ op: String, _ args: Fields = [:]) {
    guard ready else { return }
    let gen = serial
    Task { @MainActor in
      do {
        let info = try await send(op, args, Data(), gen)
        if let url = info["next"] as? String { navigate(url, by: args["by"] as? Int) }
        if let n = info["count"] as? Int {
          status.stringValue =
            n == 0 ? "No matches" : "Match \(((args["index"] as? Int ?? 0)%n)+1) of \(n)"
        }
        if op == "scroll" {
          drawing = false
          wheel(0)
        }
      } catch { if gen == serial { failure(error) } }
    }
  }
  func failure(_ error: Error) {
    drawing = false
    if worker?.isRunning != true {
      worker = nil
      current = ""
      canvas.page = nil
    }
    ready = !current.isEmpty
    address.stringValue = current
    status.stringValue = "Couldn’t load page. " + error.localizedDescription
  }
  func navigate(_ url: String, by: Int? = nil, typed: Bool = false) {
    serial += 1
    pending?.cancel()
    let gen = serial
    ready = false
    scroll = 0
    drawing = false
    query = ""
    index = 0
    status.stringValue = "Loading…"
    window.makeFirstResponder(canvas)
    address.stringValue = current
    pending = Task { @MainActor in
      do {
        try Task.checkCancellation()
        if worker == nil { worker = try Renderer() }
        var destination = url
        if typed {
          let resolved = try await send("resolve", ["url": url], Data(), gen)
          guard let address = resolved["next"] as? String else { throw URLError(.badURL) }
          destination = address
        }
        var final = destination
        var data = Data()
        if destination != home && destination != "webly://about/" {
          guard let u = URL(string: destination), secure(u) else { throw URLError(.unsupportedURL) }
          let result = try await Network.get(u)
          final = result.0.absoluteString
          data = result.1
        }
        var params: Fields = ["url": final]
        if let by { params["by"] = by }
        let info = try await send("load", params, data, gen)
        current = final
        address.stringValue = final
        ready = true
        updateStar()
        status.stringValue = "Webly preview   ·   Remote scripts disabled"
        guard let u = URL(string: final), secure(u), let resources = info["resources"] as? [Fields]
        else { return }
        var used = 0
        var count = 0
        for resource in resources {
          try Task.checkCancellation()
          guard let path = resource["url"] as? String, let sub = URL(string: path),
            sameOrigin(sub, u)
          else { continue }
          let img = resource["image"] as? Bool ?? false
          guard let (_, bytes) = try? await Network.get(sub, origin: u, image: img) else {
            continue
          }
          if img {
            guard let (w, h, rgba) = await Network.image(bytes) else { continue }
            used += rgba.count
            if used > 24 << 20 { break }
            _ = try await send("image", ["url": path, "w": w, "h": h], rgba, gen)
          } else {
            used += bytes.count
            if used > 4 << 20 { break }
            _ = try await send("css", ["url": path], bytes, gen)
          }
          count += 1
          if count == 1 || count % 4 == 0 { _ = try await send("draw", [:], Data(), gen) }
        }
        if count > 1 { _ = try await send("draw", [:], Data(), gen) }
      } catch { if gen == serial { failure(error) } }
    }
  }
}
@MainActor final class App: NSObject, NSApplicationDelegate {
  var tabs: [Tab] = []
  var commands: [NSMenuItem] = []
  @MainActor func open(_ after: NSWindow? = nil) {
    let t = Tab()
    tabs.append(t)
    t.show(after: after)
  }
  @objc func newWindow() { open() }
  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
  func applicationDidFinishLaunching(_ notification: Notification) {
    let menu = NSMenu()
    func group(_ name: String) -> NSMenu {
      let m = NSMenu(title: name)
      menu.addItem(withTitle: name, action: nil, keyEquivalent: "").submenu = m
      return m
    }
    let main = group("Webly")
    main.addItem(
      withTitle: "Quit Webly", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    let file = group("File")
    file.addItem(withTitle: "New Window", action: #selector(newWindow), keyEquivalent: "n").target =
      self
    commands.append(
      file.addItem(withTitle: "New Tab", action: #selector(Tab.newTab), keyEquivalent: "t"))
    file.addItem(
      withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
    let edit = group("Edit")
    for (name, key, sel) in [
      ("Cut", "x", "cut:"), ("Copy", "c", "copy:"), ("Paste", "v", "paste:"),
      ("Select All", "a", "selectAll:"), ("Find…", "f", "find"), ("Find Next", "g", "findNext"),
    ] {
      let item = edit.addItem(
        withTitle: name, action: NSSelectorFromString(sel), keyEquivalent: key)
      if !sel.hasSuffix(":") { commands.append(item) }
    }
    let go = group("Go")
    for (name, key, sel) in [
      ("Open Location", "l", "focus"), ("Back", "[", "previous"), ("Forward", "]", "next"),
      ("Reload", "r", "refresh"), ("Toggle Bookmark", "d", "bookmark"),
    ] {
      commands.append(
        go.addItem(withTitle: name, action: NSSelectorFromString(sel), keyEquivalent: key))
    }
    NSApp.windowsMenu = group("Window")
    NSApp.mainMenu = menu
    open()
    if CommandLine.arguments.contains("--smoke-test") {
      Task { @MainActor in
        let tab = tabs[0]
        @MainActor func waitFor(_ title: String) async {
          for _ in 0..<500 {
            if tab.window.title == title && tab.canvas.page != nil && tab.address.stringValue != ""
            {
              return
            }
            try? await Task.sleep(nanoseconds: 50_000_000)
          }
          print("Failed to render", title, tab.status.stringValue)
          exit(1)
        }
        await waitFor("Webly")
        guard tab.canvas.bounds.width > 500 && tab.canvas.bounds.height > 300 else {
          print("Layout error", tab.canvas.bounds)
          exit(1)
        }
        let root = tab.window.contentView!
        let initial = tab.window.frame
        for width in [initial.width, 560, initial.width] {
          tab.window.setFrame(
            NSRect(x: initial.minX, y: initial.minY, width: width, height: initial.height),
            display: true)
          root.layoutSubtreeIfNeeded()
          let rect = tab.address.convert(tab.address.bounds, to: root)
          print("Address field", rect, "page", tab.canvas.frame)
          guard rect.width > 160, rect.height >= 18, root.bounds.contains(rect),
            rect.minY >= tab.canvas.frame.maxY,
            !tab.address.isHiddenOrHasHiddenAncestor, tab.address.isEditable,
            tab.back.frame.width >= 28, tab.back.frame.height >= 28,
            tab.back.convert(tab.back.bounds, to: root).minY >= tab.canvas.frame.maxY
          else {
            print("Browser controls collapsed or overlapped the page")
            exit(1)
          }
        }
        // Check painted pixels in the actual window, not just layout frames.
        // A completely overpainted address still has a valid frame and can take focus.
        let field = tab.address.convert(tab.address.bounds, to: root)
        guard let bitmap = root.bitmapImageRepForCachingDisplay(in: root.bounds) else { exit(1) }
        root.cacheDisplay(in: root.bounds, to: bitmap)
        let sx = CGFloat(bitmap.pixelsWide) / root.bounds.width
        let sy = CGFloat(bitmap.pixelsHigh) / root.bounds.height
        var lo: CGFloat = 1
        var hi: CGFloat = 0
        for y in Int(
          (root.bounds.height - field.maxY) * sy)..<Int((root.bounds.height - field.minY) * sy)
        {
          for x in Int(field.minX * sx)..<Int((field.minX + 120) * sx) {
            if let color = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB) {
              lo = min(lo, color.brightnessComponent)
              hi = max(hi, color.brightnessComponent)
            }
          }
        }
        guard hi - lo > 0.25 else {
          print("Address text was not painted", lo, hi)
          exit(1)
        }
        tab.focus()
        guard tab.address.currentEditor() != nil else {
          print("Cannot focus address")
          exit(1)
        }
        guard commands.allSatisfy({ $0.target === tab }) else {
          print("Menu target missing")
          exit(1)
        }
        tab.navigate("webly://about/")
        await waitFor("About Webly")
        tab.previous()
        await waitFor("Webly")
        guard tab.forward.isEnabled else {
          print("History error")
          exit(1)
        }
        if CommandLine.arguments.contains("--network-test") {
          tab.address.stringValue = "example.org"
          tab.go()
          await waitFor("Example Domain")
          guard tab.address.stringValue.hasPrefix("https://example.org") else {
            print("Address mismatch")
            exit(1)
          }
          print("HTTPS load through address bar passed")
        }
        tab.newTab()
        guard tabs.count == 2 else {
          print("New tab failed")
          exit(1)
        }
        tabs.last?.window.close()
        print("Native start, layout, menus, navigation, history and tabs passed")
        NSApp.terminate(nil)
      }
    } else {
      NSApp.activate(ignoringOtherApps: true)
    }
  }
}
signal(SIGPIPE, SIG_IGN)
let application = NSApplication.shared
let app = MainActor.assumeIsolated { App() }
application.setActivationPolicy(.regular)
application.delegate = app
application.run()
