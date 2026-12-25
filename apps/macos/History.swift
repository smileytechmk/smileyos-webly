/// The pages of one tab. The app keeps them: a renderer sees only its own page, and cannot read or
/// change where the tab has been. Failed navigations leave everything as it was.
struct History {
  struct Entry {
    var url: String
    var scroll = 0
    /// The page answered a sent form. Asking for it again could repeat an order.
    var posted = false
  }
  private var entries: [Entry] = []
  private var cursor = 0

  /// The entry this many steps away. Zero is the page itself.
  subscript(by: Int) -> Entry? {
    entries.indices.contains(cursor + by) ? entries[cursor + by] : nil
  }
  mutating func commit(_ url: String, by: Int?, posted: Bool, leaving scroll: Int) {
    if !entries.isEmpty { entries[cursor].scroll = scroll }
    if let by, self[by] != nil {
      cursor += by
      entries[cursor].url = url
      entries[cursor].posted = posted
    } else if self[0]?.url != url || self[0]?.posted != posted {
      entries.removeSubrange((entries.isEmpty ? 0 : cursor + 1)...)
      entries.append(Entry(url: url, posted: posted))
      if entries.count > 256 { entries.removeFirst() }
      cursor = entries.count - 1
    }
  }
}
