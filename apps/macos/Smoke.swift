import AppKit

extension App {
  func smokeTest() async {
    let tab = tabs[0]
    @MainActor func waitFor(_ title: String) async {
      for _ in 0..<500 {
        if tab.window.title == title && tab.canvas.page != nil && tab.address.stringValue != "" {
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
    @MainActor func check(_ condition: Bool, _ reason: String) {
      if !condition {
        print("Browsing test failed", reason, tab.status.stringValue, tab.canvas.scroll)
        exit(1)
      }
    }
    @MainActor func eventually(_ reason: String, _ f: () -> Bool) async {
      for _ in 0..<400 {
        if f() { return }
        try? await Task.sleep(nanoseconds: 50_000_000)
      }
      check(false, reason)
    }
    let svgPrefix = "data:image/svg+xml;utf8,<svg viewbox='0 0 20 20' style='color:%23087ea4;'>"
    let icon = svgPrefix + "<circle cx='10' cy='10' r='8' fill='currentColor'/></svg>"
    let decoder = Pictures()
    let sample = await decoder.icon(icon, width: 20, height: 20)
    check(sample?.rgba.contains(255) == true, "passive inline vector image painted")
    for shape in ["<image href='file:///no'/>", "<use/>", "<script/>", "<!DOCTYPE svg>",
                  "<path fill='url(other)'/>", "<foreignObject/>"] {
      let refused = await decoder.icon(svgPrefix + shape + "</svg>", width: 20, height: 20)
      check(refused == nil, "reject active or external vector content")
    }
    decoder.close()
    for (host, site) in [
      "www.example.com": "example.com", "a.b.example.co.uk": "example.co.uk",
      "me.github.io": "me.github.io", "x.me.github.io": "me.github.io", "shop.com.mk": "shop.com.mk",
      "example.com": "example.com", "co.uk": "co.uk", "127.0.0.1": "127.0.0.1",
      "10.0.0.1": "10.0.0.1", "localhost": "localhost", "::1": "::1",
    ] {
      check(Cookies.site(host) == site, "site of \(host): \(Cookies.site(host))")
    }
    var past = History()
    check(past[0] == nil && past[-1] == nil, "empty history")
    for url in ["a", "b", "c"] { past.commit(url, by: nil, posted: false, leaving: 5) }
    check(past[-1]?.url == "b" && past[-1]?.scroll == 5 && past[1] == nil, "history")
    past.commit("b", by: -1, posted: false, leaving: 70)
    check(past[0]?.url == "b" && past[1]?.url == "c" && past[1]?.scroll == 70, "back")
    past.commit("b", by: nil, posted: true, leaving: 0)
    check(past[0]?.posted == true && past[-1]?.posted == false && past[1] == nil, "form answer")
    for n in 0..<300 { past.commit("\(n)", by: nil, posted: false, leaving: 0) }
    check(past[-255]?.url == "44" && past[-256] == nil, "history limit")
    // The cases of resource_policy in crates/browser: both sides have to agree.
    let site = URL(string: "https://news.example.org/story")!
    let nas = URL(string: "https://localhost:8443/")!
    for url in [
      "https://news.example.org/a.css", "https://cdn.jsdelivr.net/npm/x.css", "https://8.8.8.8/x",
      "https://172.32.0.1/x", "https://100.128.0.1/x",
    ] {
      check(mayContact(URL(string: url)!, from: site), "contact " + url)
    }
    for url in [
      "http://cdn.example.org/a.css", "https://localhost/x", "https://printer/x",
      "https://nas.local/x", "https://nas.local./x", "https://127.0.0.1:8443/x", "https://127.1/x",
      "https://2130706433/x", "https://0x7f.0.0.1/x", "https://10.1.2.3/x", "https://192.168.1.1/x",
      "https://172.16.0.9/x", "https://100.64.0.1/x", "https://169.254.1.1/x", "https://[::1]/x",
      "https://[::ffff:127.0.0.1]/x", "https://1%327.0.0.1/x",
    ] {
      // An address that does not even parse is not contacted either.
      check(URL(string: url).map { mayContact($0, from: site) } != true, "refuse " + url)
    }
    check(mayContact(URL(string: "https://127.0.0.1:8443/x")!, from: nas), "local page, local file")
    check(PageField(["caret": [0, 0, 9], "selection": [Int.max, 1]]) == nil, "sane selection")
    NSApp.activate(ignoringOtherApps: true)
    tab.window.makeKeyAndOrderFront(nil)
    await eventually("Activate test window") { tab.window.isKeyWindow }
    let canvas = tab.canvas
    @MainActor func mouse(
      _ type: NSEvent.EventType, _ p: NSPoint, count: Int = 1, flags: NSEvent.ModifierFlags = []
    ) {
      let location = canvas.convert(p, to: nil)
      guard
        let e = NSEvent.mouseEvent(
          with: type, location: location, modifierFlags: flags,
          timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: tab.window.windowNumber,
          context: nil, eventNumber: 0, clickCount: count, pressure: 1)
      else { exit(1) }
      if tab.window.isKeyWindow {
        tab.window.sendEvent(e)
      } else {
        // Native dispatch ignores clicks in background smoke-test windows.
        switch type {
        case .leftMouseDown: canvas.mouseDown(with: e)
        case .leftMouseDragged: canvas.mouseDragged(with: e)
        case .leftMouseUp: canvas.mouseUp(with: e)
        default: exit(1)
        }
      }
    }
    @MainActor func gesture(_ r: NSRect, clicks: Int = 1, drag: Bool = true, reverse: Bool = false)
    {
      let left = NSPoint(x: r.minX + 0.5, y: r.midY)
      let right = NSPoint(x: r.maxX - 0.5, y: r.midY)
      let start = drag ? (reverse ? right : left) : NSPoint(x: r.midX, y: r.midY)
      let end = drag ? (reverse ? left : right) : start
      mouse(.leftMouseDown, start, count: clicks)
      if drag { mouse(.leftMouseDragged, end, count: clicks) }
      mouse(.leftMouseUp, end, count: clicks)
    }
    @MainActor func shortcut(_ key: String) {
      guard
        let e = NSEvent.keyEvent(
          with: .keyDown, location: .zero, modifierFlags: [.command],
          timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: tab.window.windowNumber,
          context: nil, characters: key, charactersIgnoringModifiers: key, isARepeat: false,
          keyCode: key == "a" ? 0 : 8)
      else { exit(1) }
      if tab.window.isKeyWindow {
        check(NSApp.mainMenu?.performKeyEquivalent(with: e) == true, "Edit shortcut " + key)
      } else if key == "a" {
        canvas.selectAll(nil)
      } else {
        canvas.copy(nil)
      }
    }
    @MainActor func copyText() async -> String {
      guard let board = testClipboard else { exit(1) }
      board.clearContents()
      shortcut("c")
      await eventually("No selection on private test pasteboard") {
        board.string(forType: .string) != nil
      }
      return board.string(forType: .string) ?? ""
    }
    let wrapper =
      "https://duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.org%2F%3Fa%3DC%252B%252B%26b%3D2&rut=test"
    check(
      (try? WebSearch.destination(wrapper)) == "https://example.org/?a=C%2B%2B&b=2",
      "nested link encoding")
    check(
      (try? WebSearch.destination("https://duckduckgo.com/l/?uddg=javascript:bad")) == nil,
      "non-HTTPS link")
    check(
      (try? WebSearch.destination("https://duckduckgo.com/l/?uddg=https://user:pw@example.org/"))
        == nil, "credentials")
    let other = "https://example.org/l/?uddg=https://example.com/"
    check((try? WebSearch.destination(other)) == other, "unrelated link")
    check(WebSearch.term(WebSearch.results("C++ & вода")) == "C++ & вода", "search encoding")
    check(
      (try? WebSearch.destination("https://duckduckgo.com/")) == Place.web.location(), "search home"
    )

    let exampleThumb = URL(
      string: "https://thumb.wikimedia.org/wikipedia/commons/thumb/2/28/test.png")!
    let wiki = URL(string: "https://en.wikipedia.org/wiki/Test")!
    check(Learning.wikipediaThumbnail(exampleThumb, from: wiki), "Commons image")
    check(
      !Learning.wikipediaThumbnail(exampleThumb, from: URL(string: "https://example.org/")!),
      "foreign page image")
    check(
      !Learning.wikipediaThumbnail(
        URL(string: "https://example.org/wikipedia/commons/thumb/a.png")!, from: wiki),
      "foreign image host")
    check(
      !Learning.wikipediaThumbnail(
        URL(string: "https://thumb.wikimedia.org/wikipedia/commons/thumb/../../../other")!,
        from: wiki), "unexpected thumbnail path")
    let page = tab.startPage
    guard let icon = artwork("Webly", "icns"), icon.isValid,
      Bundle.main.object(forInfoDictionaryKey: "CFBundleIconFile") as? String == "Webly.icns",
      artwork("Start")?.isValid == true, page.cards.count == 6,
      page.cards.allSatisfy({ $0.image?.isValid == true }),
      !tab.browserPage.isHidden, tab.canvas.isHidden, page.search.isEditable,
      Place.parse(Place.wikipedia.location("C++ & 100% #1"))?.1 == "C++ & 100% #1"
    else {
      print("Missing app icon or start page controls")
      exit(1)
    }
    let initial = tab.window.frame
    for width in [initial.width, 560, initial.width] {
      tab.window.setFrame(
        NSRect(x: initial.minX, y: initial.minY, width: width, height: initial.height),
        display: true)
      root.layoutSubtreeIfNeeded()
      let rect = tab.address.convert(tab.address.bounds, to: root)
      print("Address field", rect, "page", tab.canvas.frame)
      let control = page.search.convert(page.search.bounds, to: root)
      guard root.bounds.contains(control), control.width > 150,
        !page.search.isHiddenOrHasHiddenAncestor,
        tab.rail.bounds.width == 72, tab.rail.frame.maxX <= tab.canvas.frame.minX,
        page.cards.allSatisfy({ page.bounds.contains($0.frame) }),
        Set(page.cards.map { $0.frame.minY }).count == (width == 560 ? 2 : 1),
        rect.width > 160, rect.height >= 18, root.bounds.contains(rect),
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
    tab.window.makeFirstResponder(page.search)
    guard page.search.currentEditor() != nil else {
      print("Cannot focus home search")
      exit(1)
    }
    var visits = Visits()
    for url in ["a", "a", "b"] { visits.record(Link(url: url, title: url)) }
    guard visits.unique(ranked: false).map({ $0.url }) == ["b", "a"],
      visits.unique(ranked: true).first?.detail == "2 visits"
    else {
      print("Recent or most visited list failed")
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
    tab.navigate("duckduckgo.com", typed: true)
    await waitFor("Web")
    check(
      page.place == .web && page.search.placeholderString?.contains("web") == true,
      "Web search home")
    tab.start()
    await waitFor("Webly")
    tab.navigate("webly://about/")
    await waitFor("About Webly")
    guard let link = canvas.hits.first(where: { $0.link == home }) else { exit(1) }
    let linkRect = canvas.viewRect(link.rect)
    gesture(linkRect, reverse: true)
    await eventually("Reverse drag over a link") { canvas.selected && !canvas.highlights.isEmpty }
    let selectedLink = await copyText()
    check(
      selectedLink == "Back to start" && tab.window.title == "About Webly",
      "drag navigated or failed to copy link")
    guard let title = canvas.hits.first(where: { $0.rect.height > 34 }) else { exit(1) }
    let titleRect = canvas.viewRect(title.rect)
    gesture(
      NSRect(x: titleRect.minX + 10, y: titleRect.minY, width: 20, height: titleRect.height),
      clicks: 2, drag: false)
    try? await Task.sleep(nanoseconds: 100_000_000)
    check(await copyText() == "About", "Double click selection")
    gesture(titleRect, clicks: 3, drag: false)
    try? await Task.sleep(nanoseconds: 100_000_000)
    check(await copyText() == "About Webly", "Triple click selection")
    shortcut("a")
    try? await Task.sleep(nanoseconds: 100_000_000)
    let allText = await copyText()
    check(allText.contains("Webly draws this page") && allText.contains("Command-D"), "select all")
    print("Native mouse selection, copy, select all and link dragging passed")

    tab.previous()
    await waitFor("Webly")
    guard tab.forward.isEnabled else {
      print("History error")
      exit(1)
    }
    tab.next()
    await waitFor("About Webly")
    tab.bookmark()
    tab.saved()
    await waitFor("Pinned")
    guard page.cards.first?.destination == "webly://about/" else {
      print("Pin failed")
      exit(1)
    }
    page.cards.first?.performClick(nil)
    await waitFor("About Webly")
    tab.bookmark()
    guard tab.bookmarks.isEmpty else {
      print("Unpin failed")
      exit(1)
    }
    tab.history()
    await waitFor("History")
    tab.start()
    await waitFor("Webly")
    if CommandLine.arguments.contains("--network-test") {
      tab.focus()
      tab.address.stringValue = "solar system"
      tab.go()
      await eventually("DuckDuckGo results") {
        !tab.refine.isHidden && tab.window.title.contains("DuckDuckGo")
      }
      check(tab.refine.stringValue == "solar system", "query field")
      // The site's style sheet comes from another host and moves the results.
      await eventually("Result styles") { !tab.loading }
      guard
        let result = canvas.hits.first(where: {
          $0.link?.hasPrefix("https://en.wikipedia.org/wiki/") == true
        })
      else {
        print("No visible Wikipedia result")
        exit(1)
      }
      let resultRect = canvas.viewRect(result.rect)
      gesture(resultRect)
      await eventually("Result selection") { canvas.selected }
      let resultTitle = await copyText()
      check(resultTitle.contains("Wikipedia"), "selectable search result")
      gesture(resultRect, drag: false)
      await eventually("Open Wikipedia result") {
        tab.address.stringValue.hasPrefix("https://en.wikipedia.org/wiki/")
          && tab.window.title.contains("Wikipedia")
      }
      await eventually("Article styles and pictures") { !tab.loading }
      tab.command("find", ["url": "gravitationally", "index": 0])
      await eventually("Find in article") { tab.status.stringValue.hasPrefix("Match") }

      guard
        let body = canvas.hits.first(where: {
          $0.rect.width > 85 && $0.link == nil && $0.rect.minY > 30
        })
      else {
        print("No article text")
        exit(1)
      }
      gesture(canvas.viewRect(body.rect))
      await eventually("Wikipedia selection") { canvas.selected }
      let phrase = await copyText()
      check(!phrase.isEmpty, "Wikipedia copy")

      let beforeScroll = canvas.scroll
      tab.wheel(240)
      await eventually("Scroll down article") { canvas.scroll > beforeScroll }
      check(await copyText() == phrase, "Selection lost after scrolling")
      tab.wheel(-240)
      await eventually("Scroll back") { canvas.scroll == beforeScroll }
      let oldURL = tab.address.stringValue
      guard
        let inner = canvas.hits.first(where: {
          $0.rect.minY > 0 && $0.link?.hasSuffix("/wiki/Sun") == true
        })
      else {
        print("No inline link")
        exit(1)
      }
      gesture(canvas.viewRect(inner.rect), drag: false)
      await eventually("Follow an ordinary article link") {
        tab.address.stringValue.hasSuffix("/wiki/Sun")
      }
      tab.previous()
      await eventually("Recover article and position") {
        tab.address.stringValue == oldURL && canvas.scroll == beforeScroll
      }
      print("Selection through scroll, inline article link and position recovery passed")
      tab.previous()
      await eventually("Back to search") {
        tab.window.title.contains("DuckDuckGo") && !tab.refine.isHidden
      }
      tab.refine.stringValue = "example domain"
      tab.refine.sendAction(tab.refine.action, to: tab.refine.target)
      await eventually("Search again") {
        tab.window.title.localizedCaseInsensitiveContains("example domain")
      }
      tab.window.setFrame(
        NSRect(x: initial.minX, y: initial.minY, width: 560, height: initial.height), display: true)
      await eventually("Narrow results") { canvas.pageSize.width == 488 }
      check(!tab.refine.isHidden && tab.refine.frame.width > 420, "Search field on resize")
      tab.window.setFrame(initial, display: true)
      await eventually("Resize back") { canvas.pageSize.width == 968 }

      print("Web results, direct link, article selection, find, Back and new search passed")

      tab.address.stringValue = "example.org"
      tab.go()
      await waitFor("Example Domain")
      guard tab.address.stringValue.hasPrefix("https://example.org") else {
        print("Address mismatch")
        exit(1)
      }
      print("HTTPS load through address bar passed")
      tab.start()
      await waitFor("Webly")
      guard page.cards.first?.title == "Example Domain" else {
        print("Missing recent page")
        exit(1)
      }
      page.sections.selectedSegment = 3
      page.refresh()
      page.cards.first?.performClick(nil)
      await waitFor("Space · Wikipedia")
      guard page.cards.first?.destination.hasPrefix("https://en.wikipedia.org/") == true
      else {
        print("Missing Wikipedia results")
        exit(1)
      }
      tab.navigate(Place.pictures.location())
      await waitFor("Pictures")
      page.search.stringValue = "volcanoes"
      page.runSearch()
      await waitFor("volcanoes · Pictures")
      for _ in 0..<300 {
        if page.cards.contains(where: { $0.thumbnail != nil }) { break }
        try? await Task.sleep(nanoseconds: 50_000_000)
      }
      guard let tile = page.cards.first(where: { $0.thumbnail != nil }), let image = tile.thumbnail,
        let png = StartPage.previewPNG(image), NSImage(data: png) != nil
      else {
        print("No decodable picture preview")
        exit(1)
      }
      tile.performClick(nil)
      guard let sheet = tab.window.attachedSheet else {
        print("Preview did not open")
        exit(1)
      }
      tab.window.endSheet(sheet, returnCode: .alertThirdButtonReturn)
      print("Recent pages, Wikipedia, Commons, picture preview and PNG encoding passed")
    }
    tab.newTab()
    guard tabs.count == 2 else {
      print("New tab failed")
      exit(1)
    }
    tabs.last?.window.close()
    print("Native icon, rail, start page, layout, menus, navigation, history, pins and tabs passed")
    testClipboard?.releaseGlobally()
    NSApp.terminate(nil)
  }
}
