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
    tab.navigate("webly://about/")
    await waitFor("About Webly")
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
    NSApp.terminate(nil)
  }
}
