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
      print("Parallel loading, sheet order, Back from memory and Reload passed")

      testClipboard?.releaseGlobally()
      print("LOCAL TEST PASSED")
      exit(0)
    }
  }

  extension Canvas {
    /// Page colour at a view point, as red, green, blue.
    func color(_ x: Int, _ y: Int) -> [Int] {
      guard let page, let data = page.dataProvider?.data as Data? else { return [] }
      let k = page.width / max(1, Int(bounds.width))
      let i = y * k * page.bytesPerRow + x * k * 4
      guard i + 3 < data.count else { return [] }
      return [Int(data[i + 2]), Int(data[i + 1]), Int(data[i])]
    }
  }
#endif
