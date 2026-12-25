import AppKit

/// Typing into a field of the page. The renderer keeps the text and the caret. This view passes
/// on keys, input methods and the Edit menu, and remembers only what macOS asks for in between.
struct PageField {
  let caret: NSRect
  let selection: NSRange
  /// A password. It is not copied, and other programs do not get its keys.
  let secret: Bool
  init?(_ info: Any?) {
    guard let info = info as? Fields, let c = info["caret"] as? [Int], c.count == 3,
      let s = info["selection"] as? [Int], s.count == 2,
      s.allSatisfy({ (0...8 << 20).contains($0) })
    else { return nil }
    caret = NSRect(x: c[0], y: c[1], width: 1, height: c[2])
    selection = NSRange(location: s[0], length: s[1])
    secret = info["secret"] as? Bool ?? true
  }
}

extension Canvas: @preconcurrency NSTextInputClient, NSMenuItemValidation {
  private static let edits: [String: String] = [
    "insertNewline:": "enter", "insertLineBreak:": "enter", "insertTab:": "tab",
    "insertBacktab:": "backtab", "cancelOperation:": "blur",
    "deleteBackward:": "deleteBack", "deleteForward:": "deleteForward",
    "deleteWordBackward:": "deleteWordBack", "deleteWordForward:": "deleteWordForward",
    "deleteToBeginningOfLine:": "deleteToStart", "deleteToEndOfLine:": "deleteToEnd",
    "deleteToEndOfParagraph:": "deleteToEnd",
    "moveLeft:": "left", "moveRight:": "right", "moveBackward:": "left", "moveForward:": "right",
    "moveUp:": "up", "moveDown:": "down", "moveWordLeft:": "wordLeft",
    "moveWordRight:": "wordRight", "moveToBeginningOfLine:": "start", "moveToEndOfLine:": "end",
    "moveToLeftEndOfLine:": "start", "moveToRightEndOfLine:": "end",
    "moveToBeginningOfParagraph:": "start", "moveToEndOfParagraph:": "end",
    "moveToBeginningOfDocument:": "top", "moveToEndOfDocument:": "bottom",
    "scrollToBeginningOfDocument:": "top", "scrollToEndOfDocument:": "bottom",
  ]
  func edit(_ action: String, _ text: String = "", _ more: Fields = [:]) {
    tab?.command("edit", more.merging(["action": action]) { a, _ in a }, Data(text.utf8))
  }
  override func doCommand(by selector: Selector) {
    var name = NSStringFromSelector(selector)
    let extend = name.hasSuffix("AndModifySelection:")
    if extend { name = name.replacingOccurrences(of: "AndModifySelection:", with: ":") }
    if let action = Self.edits[name] { edit(action, "", ["extend": extend]) }
  }
  private func plain(_ string: Any) -> String {
    (string as? NSAttributedString)?.string ?? string as? String ?? ""
  }
  private func range(_ r: NSRange) -> Fields {
    r.location == NSNotFound ? [:] : ["replace": [r.location, r.length]]
  }
  func insertText(_ string: Any, replacementRange: NSRange) {
    let settles = marked != nil
    marked = nil
    // Composed text is replaced as a whole; the renderer knows where it is.
    edit("insert", plain(string), settles ? [:] : range(replacementRange))
  }
  func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
    let text = plain(string)
    let start = marked?.location ?? field?.selection.location ?? 0
    edit("mark", text, marked == nil ? range(replacementRange) : [:])
    marked = text.isEmpty ? nil : NSRange(location: start, length: text.utf16.count)
  }
  func unmarkText() {
    if marked != nil { edit("unmark") }
    marked = nil
  }
  func selectedRange() -> NSRange { field?.selection ?? NSRange(location: NSNotFound, length: 0) }
  func markedRange() -> NSRange { marked ?? NSRange(location: NSNotFound, length: 0) }
  func hasMarkedText() -> Bool { marked != nil }
  func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?)
    -> NSAttributedString?
  { nil }
  func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
  func characterIndex(for point: NSPoint) -> Int { NSNotFound }
  /// Where input methods and the accent menu open.
  func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
    guard let field, let window else { return .zero }
    return window.convertToScreen(convert(viewRect(field.caret), to: nil))
  }

  @objc func paste(_ sender: Any?) {
    guard field != nil, let text = tab?.readClipboard() else { return }
    unmarkText()
    // The renderer says so when a field does not take all of it.
    edit("insert", String(text.prefix(300_000)))
  }
  @objc func cut(_ sender: Any?) {
    guard let field, field.selection.length > 0, !field.secret else { return }
    tab?.command("copy")
    edit("deleteBack")
  }
  func validateMenuItem(_ item: NSMenuItem) -> Bool {
    switch item.action {
    case #selector(paste(_:)): return field != nil
    case #selector(cut(_:)): return field?.secret == false && field?.selection.length ?? 0 > 0
    case #selector(copy(_:)): return field?.secret != true
    default: return true
    }
  }

  /// The choices of a list, as a menu over it. Returns the chosen one.
  func choose(_ info: Fields) -> Int? {
    guard let items = info["items"] as? [[Any]], let r = info["rect"] as? [Int], r.count == 4
    else { return nil }
    #if LOCAL_TEST
      return testChoice
    #else
      let menu = NSMenu()
      menu.autoenablesItems = false
      var picked: Int?
      let target = MenuChoice { picked = $0 }
      for (i, item) in items.enumerated() {
        let entry = NSMenuItem(
          title: item.first as? String ?? "", action: #selector(MenuChoice.pick(_:)),
          keyEquivalent: "")
        entry.target = target
        entry.tag = i
        entry.isEnabled = item.last as? Bool ?? true
        menu.addItem(entry)
      }
      let selected = info["selected"] as? Int ?? 0
      let box = viewRect(NSRect(x: r[0], y: r[1], width: r[2], height: r[3]))
      menu.minimumWidth = box.width
      menu.popUp(
        positioning: menu.items.indices.contains(selected) ? menu.items[selected] : nil,
        at: NSPoint(x: box.minX, y: box.maxY), in: self)
      return picked
    #endif
  }
}
private final class MenuChoice: NSObject {
  let done: (Int) -> Void
  init(_ done: @escaping (Int) -> Void) { self.done = done }
  @objc func pick(_ item: NSMenuItem) { done(item.tag) }
}
