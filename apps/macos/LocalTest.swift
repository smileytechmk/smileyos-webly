// Compiled only by WEBLY_LOCAL_TEST=1 build.sh. Driven by tools/test_app.py, which owns the pages.
#if LOCAL_TEST
  import AppKit
  import Carbon.HIToolbox

  extension App {
    func localTest(_ base: String) async {
      let tab = tabs[0]
      let canvas = tab.canvas
      @MainActor func check(_ condition: Bool, _ reason: String) {
        if !condition {
          print("FAILED", reason, "| status:", tab.status.stringValue, "| title:", tab.window.title)
          exit(1)
        }
      }
      @MainActor func eventually(_ reason: String, _ f: () -> Bool) async {
        for _ in 0..<1200 {
          if f() { return }
          try? await Task.sleep(nanoseconds: 10_000_000)
        }
        check(false, reason)
      }
      @MainActor func loaded(_ title: String) async {
        await eventually("load " + title) { tab.window.title == title && !tab.loading }
      }
      @MainActor func visit(_ path: String, _ title: String) async {
        tab.navigate(base + path)
        await loaded(title)
      }
      await loaded("Webly")

      // Three sheets and twelve pictures, each held back by the server for 200 ms.
      let start = Date()
      await visit("/loading", "Loading")
      let elapsed = Date().timeIntervalSince(start)
      print(String(format: "Page with 15 slow resources finished in %.2f s", elapsed))
      check(elapsed < 1.6, "resources load in parallel")
      check(canvas.color(5, 5) == [1, 2, 200], "the last sheet in the document wins")
      check(canvas.color(20, 60) == [250, 10, 20], "pictures are painted")
      await visit("/plain", "Plain")
      tab.previous()
      await loaded("Loading")
      check(canvas.color(20, 60) == [250, 10, 20], "pictures after Back")
      tab.refresh()
      await eventually("reload") { !tab.loading }
      check(canvas.color(20, 60) == [250, 10, 20], "pictures after Reload")
      check(
        canvas.page?.width == Int(canvas.pageSize.width * tab.window.backingScaleFactor),
        "one bitmap pixel per screen pixel")
      print("Parallel loading, sheet order, Back from memory and Reload passed")

      // Stop the renderer behind a scrolled page which has history on both sides.
      await visit("/long", "Long")
      await visit("/plain", "Plain")
      tab.previous()
      await loaded("Long")
      tab.wheel(700)
      await eventually("scroll") { canvas.scroll == 700 }
      let old = tab.worker
      old?.stop()
      tab.wheel(10)
      await eventually("new renderer") { tab.worker !== old && !tab.loading }
      check(tab.window.title == "Long" && canvas.scroll == 700, "page and position after a crash")
      check(tab.status.stringValue.contains("reloaded"), "say what happened")
      check(tab.back.isEnabled && tab.forward.isEnabled, "history after a crash")
      tab.next()
      await loaded("Plain")
      tab.previous()
      await loaded("Long")
      check(canvas.scroll == 700, "position in restored history")
      // This build stops the renderer whenever it loads /crash.
      await visit("/crash", "This page isn’t working — Webly")
      check(tab.address.stringValue.hasSuffix("/crash"), "address of a page that stops")
      tab.refresh()
      await eventually("reload a page that stops") { !tab.loading }
      check(tab.window.title.hasPrefix("This page isn’t working"), "no endless reload")
      tab.previous()
      await loaded("Long")
      print("Crash recovery with history, position and no reload loop passed")

      // One renderer for each page. It hears about no other page of the tab, and the one before
      // has no say in what a typed address means.
      let first = tab.worker!
      let heard = first.told.count
      check(first.isRunning && first.told.contains { $0.contains("/long") }, "renderer of a page")
      check(!first.told.contains { $0.contains("/plain") || $0.contains("/loading") }, "no history")
      tab.address.stringValue = base + "/plain"
      tab.go()
      await loaded("Plain")
      let second = tab.worker!
      check(second !== first && first.told.count == heard, "typed address stays with the app")
      check(!second.told.contains { $0.contains("/long") }, "nothing about the page before")
      await eventually("the old renderer ends") { !first.isRunning }
      // A page that cannot be loaded leaves the one before in working order.
      tab.navigate(base + "/missing")
      await eventually("missing page") { !tab.loading }
      check(tab.worker === second && second.isRunning && canvas.page != nil, "still there")
      tab.previous()
      await loaded("Long")
      check(canvas.scroll == 700, "position after another renderer")
      tab.next()
      await loaded("Plain")
      tab.navigate(base + "/loading?slow")
      await eventually("page without its pictures") { tab.window.title == "Loading" }
      check(tab.loading, "pictures on their way")
      tab.previous()
      await loaded("Plain")
      print("A renderer for each page, without the history of the tab, passed")

      // Styles and pictures from another host, with trackers and redirects that must not be followed.
      await visit("/cdn", "CDN")
      check(canvas.color(5, 5) == [4, 90, 60], "style sheet from another host")
      check(canvas.color(20, 60) == [250, 10, 20], "picture from another host")
      check(!tab.window.title.contains("�"), "charset")
      print("Styles and pictures from another host passed")

      // Two pictures stop their decoder and one is damaged. The others and the page stay.
      let before = Pictures.started
      await visit("/broken", "Broken")
      for y in [60, 140, 220] {
        check(canvas.color(20, y) == [250, 10, 20], "picture after a broken one at \(y)")
      }
      check(Pictures.started - before == 3, "a new decoder after each stop")
      let loads = tab.worker?.told.filter { $0.contains("load") }.count
      check(tab.worker?.isRunning == true && loads == 1, "the page keeps its renderer")
      print("Pictures that stop the decoder passed")

      // Type with real key events, choose, send with POST and with GET.
      @MainActor func key(_ code: UInt16, _ text: String, _ flags: NSEvent.ModifierFlags = []) {
        canvas.keyDown(
          with: NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
            windowNumber: tab.window.windowNumber, context: nil, characters: text,
            charactersIgnoringModifiers: text, isARepeat: false, keyCode: code)!)
      }
      @MainActor func press(_ x: Int, _ y: Int) {
        let r = canvas.viewRect(NSRect(x: x, y: y, width: 0, height: 0))
        let at = canvas.convert(r.origin, to: nil)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
          let e = NSEvent.mouseEvent(
            with: type, location: at, modifierFlags: [], timestamp: 0,
            windowNumber: tab.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
            pressure: 1)!
          if type == .leftMouseDown { canvas.mouseDown(with: e) } else { canvas.mouseUp(with: e) }
        }
      }
      await visit("/form", "Form")
      press(190, 15)
      await eventually("focus") { canvas.field?.selection.location == 3 }
      check(tab.window.firstResponder === canvas, "keys go to the page")
      for c in " Bo" {
        canvas.insertText(String(c), replacementRange: NSRange(location: NSNotFound, length: 0))
      }
      key(51, "\u{7f}")
      await eventually("typing and Delete") { canvas.field?.selection.location == 5 }
      canvas.setMarkedText(
        "´", selectedRange: NSRange(location: 1, length: 0),
        replacementRange: NSRange(location: NSNotFound, length: 0))
      check(
        canvas.hasMarkedText() && canvas.markedRange() == NSRange(location: 5, length: 1),
        "composing")
      canvas.insertText("é", replacementRange: NSRange(location: NSNotFound, length: 0))
      await eventually("composed letter") {
        canvas.field?.selection.location == 6 && !canvas.hasMarkedText()
      }
      check(
        canvas.firstRect(forCharacterRange: NSRange(), actualRange: nil).height > 5,
        "place for input methods")
      key(48, "\t")
      await eventually("Tab") {
        canvas.field?.selection.location == 0 && canvas.field?.caret.minY ?? 0 > 30
      }
      tab.writeClipboard("one\ntwo & three")
      canvas.paste(nil)
      await eventually("paste") { canvas.field?.selection.location == 15 }
      canvas.selectAll(nil)
      await eventually("select all") { canvas.field?.selection.length == 15 }
      canvas.cut(nil)
      await eventually("cut") { canvas.field?.selection == NSRange(location: 0, length: 0) }
      canvas.paste(nil)
      await eventually("paste again") { canvas.field?.selection.location == 15 }
      canvas.testChoice = 1
      press(50, 135)
      await eventually("menu closes the field") { canvas.field == nil }
      try? await Task.sleep(nanoseconds: 200_000_000)
      press(20, 165)
      press(20, 165)  // an impatient second click must not send twice
      await loaded("Answer")
      check(!tab.canvas.isHidden && canvas.field == nil, "answer page")
      tab.refresh()
      await loaded("Send the form again? — Webly")
      tab.previous()
      await loaded("Form")
      tab.next()
      await loaded("Send the form again? — Webly")
      tab.worker?.stop()
      tab.wheel(10)
      await eventually("crash on an answer") { tab.worker?.isRunning == true && !tab.loading }
      check(tab.window.title.hasPrefix("Send the form again?"), "no form after a crash")
      await visit("/form?redirect", "Form")
      press(20, 165)
      await loaded("Plain")
      tab.refresh()
      await loaded("Plain")
      await visit("/form?get", "Form")
      press(190, 15)
      await eventually("focus") { canvas.field != nil }
      canvas.selectAll(nil)
      // As fast as possible: the letters and Return have to arrive in this order.
      for c in String(repeating: "abcdefghij", count: 10) {
        canvas.insertText(
          String(c), replacementRange: NSRange(location: NSNotFound, length: 0))
      }
      key(36, "\r")
      await loaded("Found")
      check(
        tab.address.stringValue.hasSuffix(
          "/found?who=" + String(repeating: "abcdefghij", count: 10) + "&note=&size=s&go=1"),
        "GET address, letters in order")
      print("Typing, input methods, clipboard, lists, POST, GET and no repeated form passed")

      // Sign in with a password. 127.0.0.1 plays another site.
      let other = base.replacingOccurrences(of: "localhost", with: "127.0.0.1")
      @MainActor func password(_ text: String) async {
        press(20, 45)
        await eventually("password field") { canvas.field?.secret == true }
        canvas.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
        await eventually("password typed") {
          canvas.field?.selection.location == text.utf16.count
        }
      }
      await visit("/login", "Sign in")
      await password("sécret 1")
      check(!tab.window.isKeyWindow || IsSecureEventInputEnabled(), "keys are kept private")
      tab.writeClipboard("before")
      canvas.selectAll(nil)
      await eventually("select password") { canvas.field?.selection.length == 8 }
      canvas.copy(nil)
      canvas.cut(nil)
      try? await Task.sleep(nanoseconds: 100_000_000)
      check(tab.readClipboard() == "before" && canvas.field?.selection.length == 8, "no copy")
      key(36, "\r")
      await loaded("Hello Ana")
      check(!IsSecureEventInputEnabled(), "keys are free again")
      check(tab.address.stringValue == base + "/account", "address after signing in")
      tab.refresh()
      await loaded("Hello Ana")
      check(tab.worker?.told.contains { $0.contains("s1") } == false, "no cookie in a renderer")
      tab.navigate(other + "/links")
      await loaded("Links")
      press(20, 15)
      await loaded("Hello Ana")
      tab.navigate(other + "/links")
      await loaded("Links")
      press(20, 45)
      await loaded("Transfer")
      // Passwords that would end up elsewhere.
      await visit("/phish", "Phish")
      await password("x1")
      key(36, "\r")
      await eventually("refuse another site") { tab.status.stringValue.contains("another site") }
      await visit("/leaky", "Leaky")
      await password("sécret 1")
      key(36, "\r")
      await eventually("refuse in address") { tab.status.stringValue.contains("in the address") }
      await visit("/handover", "Handover")
      await password("x1")
      key(36, "\r")
      await eventually("refuse a detour") { tab.status.stringValue.contains("pass your form on") }
      // A page from memory does not bring its old cookie back.
      await visit("/old", "Old")
      await visit("/new", "New")
      tab.previous()
      await loaded("Old")
      await visit("/age", "Age new")
      app.clearCookies()
      await visit("/account", "Signed out")
      await visit("/age", "Age none")
      print("Signing in, cookies and refused passwords passed")

      testClipboard?.releaseGlobally()
      print("LOCAL TEST PASSED")
      exit(0)
    }
  }

  extension Canvas {
    /// Page colour at a view point, as red, green, blue.
    func color(_ x: Int, _ y: Int) -> [Int] {
      guard let page, let data = page.dataProvider?.data as Data? else { return [] }
      let k = page.width / Int(pageSize.width)
      let i = y * k * page.bytesPerRow + x * k * 4
      guard i + 3 < data.count else { return [] }
      return [Int(data[i + 2]), Int(data[i + 1]), Int(data[i])]
    }
  }
#endif
