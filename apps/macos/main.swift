import AppKit

let home = "webly://home/"

@MainActor final class Tab: NSObject, NSWindowDelegate {
  let window = NSWindow(
    contentRect: NSRect(x: 0, y: 0, width: 1040, height: 730),
    styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
  let canvas = Canvas(), address = NSTextField(), status = NSTextField(labelWithString: "")
  let back = NSButton(), forward = NSButton(), star = NSButton(), reload = NSButton()
  let rail = Rail(), startPage = StartPage(), browserPage = NSScrollView()
  let refine = NSSearchField()
  private var pageTop: NSLayoutConstraint!
  private(set) var worker: Renderer?
  private var visited = History()
  private var lastStop: (url: String, time: Date)?
  /// The page is the answer to a sent form. It is never asked for again without the reader.
  private var answersForm = false
  private(set) var current = ""
  private var serial = 0, scroll: CGFloat = 0
  private var pending: Task<Void, Never>?
  private var resizeTask: Task<Void, Never>?
  private var drawing = false, ready = false
  private(set) var loading = false
  private var query = "", index = 0
  var bookmarks: [String] {
    get { app.testPins ?? UserDefaults.standard.stringArray(forKey: "WeblyBookmarks") ?? [] }
    set {
      if app.testPins != nil {
        app.testPins = newValue
      } else {
        UserDefaults.standard.set(newValue, forKey: "WeblyBookmarks")
      }
    }
  }
  @MainActor func show(
    after parent: NSWindow? = nil, at initial: String = home, from page: URL? = nil
  ) {
    window.isReleasedWhenClosed = false
    window.tabbingIdentifier = "Webly"
    window.tabbingMode = .preferred
    window.title = "Webly"
    window.delegate = self
    window.minSize = NSSize(width: 560, height: 380)
    window.center()
    canvas.tab = self
    rail.install(self)
    startPage.install(self)
    browserPage.hasVerticalScroller = true
    browserPage.autohidesScrollers = true
    browserPage.backgroundColor = .windowBackgroundColor
    browserPage.isHidden = true
    startPage.autoresizingMask = [.width]
    browserPage.documentView = startPage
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
    address.cell?.isScrollable = true
    address.setAccessibilityLabel("Search or enter an address")
    address.target = self
    address.action = #selector(go)
    address.setContentHuggingPriority(.defaultLow, for: .horizontal)
    address.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    attach(address, to: fieldArea)
    button(submit, "arrow.right.circle.fill", "Go", #selector(go), in: fieldArea)
    submit.contentTintColor = .weblyTeal
    button(star, "bookmark", "Pin this page", #selector(bookmark), in: bar)
    button(library, "list.bullet", "Pinned pages", #selector(saved), in: bar)
    button(plus, "plus", "New tab", #selector(newTab), in: bar)
    attach(divider, to: bar)
    NSLayoutConstraint.activate([
      bar.heightAnchor.constraint(equalToConstant: 56),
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
    let root = BrowserSurface(frame: window.contentView!.bounds)
    window.contentView = root
    status.textColor = .secondaryLabelColor
    status.font = .systemFont(ofSize: 11)
    status.lineBreakMode = .byTruncatingTail
    refine.isHidden = true
    refine.placeholderString = "Search DuckDuckGo"
    refine.setAccessibilityLabel("Search DuckDuckGo")
    refine.sendsWholeSearchString = true
    refine.sendsSearchStringImmediately = false
    refine.target = self
    refine.action = #selector(searchAgain)
    for v in [canvas, browserPage, rail, bar, status, refine] as [NSView] {
      v.translatesAutoresizingMaskIntoConstraints = false
      root.addSubview(v)
    }
    pageTop = canvas.topAnchor.constraint(equalTo: bar.bottomAnchor)
    NSLayoutConstraint.activate([
      bar.topAnchor.constraint(equalTo: root.topAnchor),
      bar.leftAnchor.constraint(equalTo: root.leftAnchor),
      bar.rightAnchor.constraint(equalTo: root.rightAnchor),
      pageTop,
      refine.topAnchor.constraint(equalTo: bar.bottomAnchor, constant: 8),
      refine.leadingAnchor.constraint(equalTo: rail.trailingAnchor, constant: 18),
      refine.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -18),
      refine.heightAnchor.constraint(equalToConstant: 28),
      rail.leftAnchor.constraint(equalTo: root.leftAnchor),
      rail.widthAnchor.constraint(equalToConstant: 72),
      rail.topAnchor.constraint(equalTo: bar.bottomAnchor),
      rail.bottomAnchor.constraint(equalTo: canvas.bottomAnchor),
      canvas.leftAnchor.constraint(equalTo: rail.rightAnchor),
      browserPage.topAnchor.constraint(equalTo: canvas.topAnchor),
      browserPage.leftAnchor.constraint(equalTo: canvas.leftAnchor),
      browserPage.rightAnchor.constraint(equalTo: canvas.rightAnchor),
      browserPage.bottomAnchor.constraint(equalTo: canvas.bottomAnchor),
      canvas.rightAnchor.constraint(equalTo: root.rightAnchor),
      status.topAnchor.constraint(equalTo: canvas.bottomAnchor, constant: 6),
      status.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -6),
      status.leftAnchor.constraint(equalTo: root.leftAnchor, constant: 12),
      status.rightAnchor.constraint(equalTo: root.rightAnchor, constant: -12),
      status.heightAnchor.constraint(equalToConstant: 16),
    ])
    parent?.addTabbedWindow(window, ordered: .above)
    window.makeKeyAndOrderFront(nil)
    if parent == nil && window.tabGroup?.isTabBarVisible != true { window.toggleTabBar(nil) }
    bindMenus()
    root.layoutSubtreeIfNeeded()
    navigate(initial, from: page)
  }
  @objc func searchAgain() {
    let term = refine.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
    if !term.isEmpty { navigate(WebSearch.results(term)) }
  }
  func writeClipboard(_ text: String) {
    guard !text.isEmpty else { return }
    let board = app.testClipboard ?? NSPasteboard.general
    board.clearContents()
    board.setString(text, forType: .string)
  }
  func readClipboard() -> String? {
    (app.testClipboard ?? NSPasteboard.general).string(forType: .string)
  }
  private func searchBar(_ term: String?) {
    refine.isHidden = term == nil
    refine.stringValue = term ?? ""
    pageTop.constant = term == nil ? 0 : 44
    window.contentView?.layoutSubtreeIfNeeded()
  }
  func windowDidResignKey(_ notification: Notification) { canvas.guardKeys() }
  func windowDidBecomeKey(_ notification: Notification) {
    canvas.guardKeys()
    bindMenus()
    refreshLibrary()
  }
  func refreshLibrary() {
    updateStar()
    if !browserPage.isHidden && [.home, .pins, .history].contains(startPage.place) {
      startPage.refresh()
    }
  }
  func bindMenus() {
    for item in app.commands { item.target = self }
  }
  func windowWillClose(_ notification: Notification) {
    serial += 1
    pending?.cancel()
    resizeTask?.cancel()
    canvas.endGesture()
    canvas.reset()
    startPage.cancelThumbnails()
    worker?.stop()
    worker = nil
    app.tabs.removeAll { $0 === self }
  }
  func windowDidResize(_ notification: Notification) {
    startPage.needsLayout = true
    resizeTask?.cancel()
    resizeTask = Task { @MainActor [weak self] in
      do { try await Task.sleep(nanoseconds: 100_000_000) } catch { return }
      self?.command("draw")
    }
  }
  func updateStar() {
    let pinned = bookmarks.contains(current)
    star.toolTip = pinned ? "Unpin this page" : "Pin this page"
    star.setAccessibilityLabel(star.toolTip)
    star.image = NSImage(
      systemSymbolName: pinned ? "bookmark.fill" : "bookmark",
      accessibilityDescription: star.toolTip)
    star.contentTintColor = pinned ? .weblyTeal : .labelColor
  }
  @objc func bookmark() {
    guard ready else { return }
    var items = bookmarks
    if let i = items.firstIndex(of: current) { items.remove(at: i) } else { items.append(current) }
    bookmarks = items
    app.updateLibraries()
  }
  @objc func saved() { navigate(Place.pins.location()) }
  @objc func history() { navigate(Place.history.location()) }
  @objc func demo() { navigate(home, demo: true) }
  @objc func newTab() { app.open(window) }
  @objc func focus() {
    window.makeFirstResponder(address)
    address.selectText(nil)
  }
  @objc func previous() { step(-1) }
  @objc func next() { step(1) }
  private func step(_ by: Int) {
    // Pictures may still be on their way. Only a page that has not arrived yet is waited for.
    guard ready || !loading, let entry = visited[by] else { return }
    navigate(entry.url, by: by, answersForm: entry.posted)
  }
  @objc func start() { navigate(home) }
  @objc func refresh() {
    navigate(current.isEmpty ? home : current, by: 0, answersForm: answersForm)
  }
  @objc func go() {
    let value = address.stringValue
    window.makeFirstResponder(canvas)
    navigate(value, typed: true)
  }
  @objc func find() {
    guard browserPage.isHidden else {
      status.stringValue = "Find is available on web pages."
      return
    }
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
    guard browserPage.isHidden else { return }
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
    _ op: String, _ params: Fields = [:], _ data: Data = Data(), _ generation: Int,
    to next: Renderer? = nil
  ) async throws -> Fields {
    guard serial == generation, let worker = next ?? worker else { throw CancellationError() }
    let (w, h) = size
    let density = Int(window.backingScaleFactor.rounded())
    var q: Fields = ["op": op, "w": w, "h": h, "scale": density]
    q.merge(params) { _, new in new }
    let r = try await worker.request(q, data)
    guard serial == generation else { throw CancellationError() }
    if r.info["submit"] != nil {
      return r.info.merging(["form": r.payload]) { a, _ in a }
    }
    if op == "copy" {
      if r.info["tooLarge"] as? Bool == true {
        status.stringValue = "Select less text to copy."
      } else if let text = String(data: r.payload, encoding: .utf8) {
        writeClipboard(text)
      }
      return r.info
    }
    if !r.payload.isEmpty {
      let k = r.info["scale"] as? Int ?? 1
      guard (1...3).contains(k), r.payload.count == w * k * h * k * 4,
        let provider = CGDataProvider(data: r.payload as CFData),
        let image = CGImage(
          width: w * k, height: h * k, bitsPerComponent: 8, bitsPerPixel: 32,
          bytesPerRow: w * k * 4,
          space: CGColorSpaceCreateDeviceRGB(),
          bitmapInfo: [
            .byteOrder32Little, CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue),
          ], provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
      else { throw CocoaError(.fileReadCorruptFile) }
      canvas.update(r.info, image: image, size: NSSize(width: w, height: h))
      let title = r.info["title"] as? String ?? ""
      window.title = title.isEmpty ? "Webly" : title
    } else if r.info["selected"] != nil {
      canvas.update(r.info)
    }
    return r.info
  }
  func command(_ op: String, _ args: Fields = [:], _ data: Data = Data()) {
    guard ready, browserPage.isHidden else { return }
    let gen = serial
    Task { @MainActor in
      do {
        let info = try await send(op, args, data, gen)
        // Only a click or a key may leave the page.
        let leaves = ["click", "edit"].contains(op)
        if leaves, let url = info["submit"] as? String, let form = info["form"] as? Data {
          let page = URL(string: current)
          if info["secret"] as? Bool != false,
            page.flatMap({ p in URL(string: url).map { Cookies.sameSite(p, $0) } }) != true
          {
            status.stringValue =
              "This form sends your password to another site, "
              + (URL(string: url)?.host ?? "unknown") + ". Nothing was sent."
          } else {
            navigate(url, form: form, from: page)
          }
        } else if leaves, let url = info["next"] as? String {
          navigate(url, from: URL(string: current))
        }
        if let message = info["message"] as? String { status.stringValue = message }
        if info["leave"] as? Bool == true {
          if args["action"] as? String == "tab" {
            window.selectKeyView(following: canvas)
          } else {
            window.selectKeyView(preceding: canvas)
          }
        }
        if let menu = info["menu"] as? Fields, let choice = canvas.choose(menu), gen == serial {
          command("choose", ["index": choice])
        }
        if let n = info["count"] as? Int {
          status.stringValue =
            n == 0 ? "No matches" : "Match \(((args["index"] as? Int ?? 0)%n)+1) of \(n)"
        }
        if op == "scroll" {
          drawing = false
          wheel(0)
        }
      } catch {
        guard gen == serial else { return }
        if error is RendererStopped {
          recover(current, by: 0, answersForm: answersForm)
        } else {
          failure(error)
        }
      }
    }
  }
  /// Try a page again in a new renderer. If it stops there too, show a page that says so.
  private func recover(
    _ url: String, by: Int?, typed: Bool = false, answersForm: Bool = false, from: URL? = nil
  ) {
    let again = lastStop.map { $0.url == url && $0.time.timeIntervalSinceNow > -60 } ?? false
    lastStop = (url, Date())
    navigate(
      url, by: by, typed: typed, recovery: again ? .explain : .retry, answersForm: answersForm,
      from: from)
  }
  func failure(_ error: Error) {
    drawing = false
    if error is RendererStopped || worker?.isRunning != true {
      worker = nil
      current = ""
      canvas.reset()
    }
    ready = !current.isEmpty
    searchBar(WebSearch.term(current))
    address.stringValue = current
    status.stringValue = "Couldn’t load page. " + error.localizedDescription
  }
  enum Recovery { case none, retry, explain }
  func navigate(
    _ url: String, by: Int? = nil, typed: Bool = false, demo: Bool = false,
    recovery: Recovery = .none, form: Data? = nil, answersForm: Bool = false,
    from sender: URL? = nil
  ) {
    serial += 1
    pending?.cancel()
    let gen = serial
    ready = false
    loading = true
    scroll = 0
    drawing = false
    query = ""
    index = 0
    canvas.endGesture()
    status.stringValue = "Loading…"
    window.makeFirstResponder(nil)
    address.stringValue = current
    // Reload asks the server again. Back and forward show the page as it was, if still in memory.
    let cache: URLRequest.CachePolicy =
      by == 0 && recovery == .none
      ? .reloadIgnoringLocalCacheData
      : by == nil ? .useProtocolCachePolicy : .returnCacheDataElseLoad
    pending = Task { @MainActor in
      defer { if gen == serial { loading = false } }
      do {
        try Task.checkCancellation()
        // Every page gets a renderer of its own, so that one site can neither see the next one nor
        // change it. It starts up while the page downloads. The old page stays until then.
        let renderer = try Renderer()
        var destination = url
        if typed {
          // Not by the renderer of the page before, which could send the reader elsewhere.
          let resolved = try await send("resolve", ["url": url], Data(), gen, to: renderer)
          guard let address = resolved["next"] as? String else { throw URLError(.badURL) }
          destination = address
        }
        destination = try WebSearch.destination(destination)
        var final = destination
        var data = Data()
        var unsupported: String?
        var posted = answersForm
        let native = demo ? nil : Place.parse(destination)
        var results: [Link] = []
        if let (place, term) = native {
          guard term.utf8.count <= 1024 else { throw URLError(.badURL) }
          final = place.location(term)
          if !term.isEmpty {
            results = try await Learning.search(term, pictures: place == .pictures)
          }
        } else if recovery == .explain {
          unsupported = "crash"
        } else if answersForm {
          unsupported = "form"
        } else if let form {
          guard let u = URL(string: destination), mayContact(u, from: sender) else {
            throw URLError(.unsupportedURL)
          }
          do {
            let result = try await Network.post(u, form: form, from: sender)
            final = result.0.absoluteString
            data = result.1
            posted = result.2
          } catch let response as Network.UnsupportedDocument {
            final = response.url.absoluteString
            unsupported = response.format
            posted = true
          }
        } else if destination != home && destination != "webly://about/" {
          guard let u = URL(string: destination), secure(u) else { throw URLError(.unsupportedURL) }
          do {
            let result = try await Network.get(u, cache: cache, cookies: .page(from: sender))
            final = result.0.absoluteString
            data = result.1
          } catch let response as Network.UnsupportedDocument {
            final = response.url.absoluteString
            unsupported = response.format
          }
        }
        guard serial == gen else { return }
        let searchTerm = WebSearch.term(final)
        if searchTerm != nil { try WebSearch.checkResults(data) }
        searchBar(searchTerm)
        var params: Fields = ["url": final]
        if let unsupported { params["unsupported"] = unsupported }
        let left = canvas.scroll
        if let by, let entry = visited[by] { params["scroll"] = by == 0 ? left : entry.scroll }
        let info = try await send("load", params, data, gen, to: renderer)
        worker?.stop()
        worker = renderer
        visited.commit(final, by: by, posted: posted, leaving: left)
        back.isEnabled = visited[-1] != nil
        forward.isEnabled = visited[1] != nil
        current = final
        self.answersForm = posted
        address.stringValue = final
        ready = true
        canvas.endGesture()
        startPage.cancelThumbnails()
        browserPage.isHidden = native == nil
        canvas.isHidden = native != nil
        rail.select(native?.0 ?? .web)
        status.stringValue =
          recovery == .retry && !answersForm
          ? "The page stopped and was reloaded." : "Webly preview   ·   Remote scripts disabled"
        if let (place, term) = native {
          window.title = term.isEmpty ? place.title : term + " · " + place.title
          browserPage.layoutSubtreeIfNeeded()
          startPage.setFrameSize(
            NSSize(width: browserPage.contentSize.width, height: browserPage.contentSize.height))
          startPage.show(place, term: term, links: results)
          if !term.isEmpty {
            let source = place == .pictures ? "Wikimedia Commons" : "Wikipedia"
            let hint =
              place == .pictures
              ? "Select a picture to preview it" : "Open a result to read the article"
            status.stringValue =
              String(results.count) + " results from " + source + "   ·   " + hint
          }
        } else {
          window.makeFirstResponder(canvas)
        }
        if by != 0 && !posted && (final.hasPrefix("https://") || native?.1.isEmpty == false) {
          let detail = native?.0.title ?? URL(string: final)?.host ?? final
          app.visits.record(Link(url: final, title: window.title, detail: detail))
        }
        updateStar()
        guard let u = URL(string: final), secure(u), let resources = info["resources"] as? [Fields]
        else { return }
        var used = 0
        // One process for each page: a picture cannot affect those of another site.
        let decoder = Pictures()
        defer { decoder.close() }
        // Finish the cascade before resolving inline icon colours and dimensions.
        // The renderer sends cache keys here. They never reach the URL loader.
        let addresses = { (image: Bool) in
          resources.filter { $0["image"] as? Bool == image }.prefix(image ? 64 : 16)
            .compactMap { $0["url"] as? String }
        }
        try await Network.parallel(
          addresses(false),
          { path -> Data? in
            // The renderer listed what this page may load. Redirects have to stay on the same host.
            guard let sub = URL(string: path), mayContact(sub, from: u) else { return nil }
            let cookies: Cookies.Scope = sub.host == u.host ? .page(from: u) : .none
            return try? await Network.get(
              sub, origin: sub, kind: .stylesheet, cache: cache, cookies: cookies
            ).1
          }
        ) { path, bytes in
          // The renderer applies sheets in document order, whichever arrives first.
          if let bytes, used + bytes.count <= 4 << 20 {
            used += bytes.count
            _ = try await self.send("css", ["url": path], bytes, gen)
          }
          return true
        }
        let styled = try await send("draw", ["icons": true], Data(), gen)
        var pending = 0
        if let icons = styled["icons"] as? [[Any]] {
          for icon in icons.prefix(12) {
            try Task.checkCancellation()
            guard icon.count == 3, let key = icon[0] as? String,
              let width = icon[1] as? Int, let height = icon[2] as? Int,
              let image = await decoder.icon(key, width: width, height: height),
              used + image.rgba.count <= 24 << 20
            else { continue }
            used += image.rgba.count
            _ = try await send(
              "image", ["url": key, "w": image.width, "h": image.height], image.rgba, gen)
            pending += 1
          }
        }
        if pending > 0 {
          _ = try await send("draw", [:], Data(), gen)
          pending = 0
        }
        let pictures = addresses(true).compactMap { path -> (String, URL, Bool)? in
          guard let sub = URL(string: path), mayContact(sub, from: u) else { return nil }
          return (path, sub, Learning.wikipediaThumbnail(sub, from: u))
        }
        var first = true
        try await Network.parallel(
          pictures,
          { _, sub, thumbnail -> Picture? in
            // Pictures of other hosts, also of the same owner, are asked for without cookies.
            let cookies: Cookies.Scope = sub.host == u.host ? .page(from: u) : .none
            let bytes =
              thumbnail
              ? try? await Learning.thumbnail(sub, cache: cache)
              : try? await Network.get(
                sub, origin: sub, kind: .image, cache: cache, cookies: cookies
              ).1
            guard let bytes else { return nil }
            return await decoder.decode(bytes)
          }
        ) { picture, decoded in
          guard let decoded else { return true }
          if used + decoded.rgba.count > 64 << 20 { return false }
          used += decoded.rgba.count
          _ = try await self.send(
            "image", ["url": picture.0, "w": decoded.width, "h": decoded.height], decoded.rgba, gen)
          pending += 1
          if first || pending == 4 {
            _ = try await self.send("draw", [:], Data(), gen)
            pending = 0
            first = false
          }
          return true
        }
        if pending > 0 { _ = try await send("draw", [:], Data(), gen) }
      } catch {
        guard gen == serial else { return }
        if error is RendererStopped, recovery != .explain {
          // The site may have the form already: do not send it again.
          recover(
            url, by: by, typed: typed, answersForm: answersForm || form != nil, from: sender)
        } else {
          failure(error)
        }
      }
    }
  }
}
@MainActor final class App: NSObject, NSApplicationDelegate {
  var tabs: [Tab] = []
  // Exercise pinning without reading or editing the user's real list.
  static let testing: Bool = {
    #if LOCAL_TEST
      return true
    #else
      return CommandLine.arguments.contains("--smoke-test")
    #endif
  }()
  let testClipboard = App.testing ? NSPasteboard.withUniqueName() : nil
  var testPins: [String]? = App.testing ? [] : nil
  var visits = Visits()
  func updateLibraries() { for tab in tabs { tab.refreshLibrary() } }
  var commands: [NSMenuItem] = []
  @MainActor func open(_ after: NSWindow? = nil, address: String = home, from page: URL? = nil) {
    let t = Tab()
    tabs.append(t)
    t.show(after: after, at: address, from: page)
  }
  @objc func clearCookies() {
    Cookies.clear()
    // Pages seen while signed in may still be in memory.
    Network.session.configuration.urlCache?.removeAllCachedResponses()
    for tab in tabs { tab.status.stringValue = "Cookies cleared. Reload to see pages signed out." }
  }
  @objc func newWindow() { open() }
  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
  func applicationDidFinishLaunching(_ notification: Notification) {
    if let icon = artwork("Webly", "icns") { NSApp.applicationIconImage = icon }
    let menu = NSMenu()
    func group(_ name: String) -> NSMenu {
      let m = NSMenu(title: name)
      menu.addItem(withTitle: name, action: nil, keyEquivalent: "").submenu = m
      return m
    }
    let main = group("Webly")
    main.addItem(
      withTitle: "Clear Cookies and Sign Out", action: #selector(clearCookies), keyEquivalent: ""
    ).target = self
    main.addItem(.separator())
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
      ("Reload", "r", "refresh"), ("Toggle Pin", "d", "bookmark"), ("Home", "", "start"),
      ("Pinned Pages", "", "saved"), ("History", "", "history"), ("Engine Demo", "", "demo"),
    ] {
      commands.append(
        go.addItem(withTitle: name, action: NSSelectorFromString(sel), keyEquivalent: key))
    }
    NSApp.windowsMenu = group("Window")
    NSApp.mainMenu = menu
    open()
    #if LOCAL_TEST
      if let i = CommandLine.arguments.firstIndex(of: "--local-test"),
        let base = CommandLine.arguments.dropFirst(i + 1).first
      {
        Task { @MainActor in await localTest(base) }
        return
      }
    #endif
    if CommandLine.arguments.contains("--smoke-test") {
      Task { @MainActor in
        await smokeTest()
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
