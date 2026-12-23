// Compiled only by WEBLY_LOCAL_TEST=1 build.sh. Driven by tools/test_app.py, which owns the pages.
#if LOCAL_TEST
  import AppKit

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

      // Styles and pictures from another host, with trackers and redirects that must not be followed.
      await visit("/cdn", "CDN")
      check(canvas.color(5, 5) == [4, 90, 60], "style sheet from another host")
      check(canvas.color(20, 60) == [250, 10, 20], "picture from another host")
      check(!tab.window.title.contains("�"), "charset")
      print("Styles and pictures from another host passed")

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
