use alloc::string::String;
use alloc::vec::Vec;

pub type NodeId = u32;
pub const NONE: NodeId = u32::MAX;

#[derive(Clone, Debug)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub id: String,
    pub classes: Vec<String>,
    /// Live form state (`value` of inputs / textareas / selects, `checked` of boxes).
    pub value: Option<String>,
    pub checked: Option<bool>,
    /// Foreign content (svg / math) keeps its own namespace.
    pub foreign: bool,
}

impl Element {
    pub fn new(name: &str) -> Element {
        Element {
            name: String::from(name),
            attrs: Vec::new(),
            id: String::new(),
            classes: Vec::new(),
            value: None,
            checked: None,
            foreign: false,
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|(k, _)| k == name)
    }

    pub fn has_class(&self, c: &str) -> bool {
        self.classes.iter().any(|x| x == c)
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    fn refresh_cache(&mut self, name: &str) {
        if name == "id" {
            self.id = String::from(self.attr("id").unwrap_or(""));
        } else if name == "class" {
            let v = String::from(self.attr("class").unwrap_or(""));
            self.classes = v.split_ascii_whitespace().map(String::from).collect();
        }
    }

    pub fn set_attr(&mut self, name: &str, value: &str) {
        match self.attrs.iter_mut().find(|(k, _)| k == name) {
            Some(a) => a.1 = String::from(value),
            None => self.attrs.push((String::from(name), String::from(value))),
        }
        self.refresh_cache(name);
    }

    pub fn remove_attr(&mut self, name: &str) -> bool {
        let before = self.attrs.len();
        self.attrs.retain(|(k, _)| k != name);
        self.refresh_cache(name);
        before != self.attrs.len()
    }
}

#[derive(Clone, Debug)]
pub enum NodeData {
    Document,
    /// DocumentFragment / shadow-less template content holder.
    Fragment,
    Doctype(String),
    Element(Element),
    Text(String),
    Comment(String),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub parent: NodeId,
    pub first_child: NodeId,
    pub last_child: NodeId,
    pub prev: NodeId,
    pub next: NodeId,
    pub data: NodeData,
    /// Handle of the script wrapper object (0 = none yet).
    pub js: u32,
}

impl Node {
    fn new(data: NodeData) -> Node {
        Node { parent: NONE, first_child: NONE, last_child: NONE, prev: NONE, next: NONE, data, js: 0 }
    }

    pub fn element(&self) -> Option<&Element> {
        match &self.data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn element_mut(&mut self) -> Option<&mut Element> {
        match &mut self.data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match &self.data {
            NodeData::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn is_element(&self) -> bool {
        matches!(self.data, NodeData::Element(_))
    }
}

/// One attribute change since the page last restyled. Lets the page skip a restyle
/// when no selector tests the attribute / class / id that changed.
#[derive(Clone, Debug)]
pub struct AttrChange {
    pub node: NodeId,
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// Beyond this many changes the log stops growing (the page then restyles fully).
pub const ATTR_LOG_MAX: usize = 8192;
/// Beyond this many tree / text changes the page restyles fully.
pub const STRUCT_LOG_MAX: usize = 8192;

/// An embedded page (`<iframe>`): its document lives in this same node arena as a
/// separate `NodeData::Document` node, detached from the main tree so the main
/// cascade / layout / getElementById never walk into it. Styles and the box tree
/// splice it back in under the iframe's box (see `layout::build` and `frames`).
#[derive(Clone, Debug)]
pub struct Frame {
    /// The child document node (a `NodeData::Document`); its document element is its
    /// first element child.
    pub root: NodeId,
    /// What produced the child: an `srcdoc:<hash>` key, or the resolved `src` URL. Lets the
    /// engine skip reparsing when nothing changed.
    pub key: String,
    /// The frame document's URL (`document.URL`): what it was loaded from, or `about:blank` /
    /// `about:srcdoc`. Those two take their base URL from the embedding document
    /// (`frames::base_of`).
    pub url: String,
    /// The iframe `src` (resolved) this frame was last loaded from or asked to load: a new
    /// value (a script set `src`) starts a load, a navigation inside the frame leaves it.
    pub src_seen: String,
    /// A navigation a script, a link or a form asked for; the host loads it (`frames::take_loads`).
    pub nav: Option<FrameNav>,
    /// `document.referrer` of the frame document.
    pub referrer: String,
    /// The frame document finished loading: the script side fires `load` at the frame's
    /// window and at the iframe element on its next tick (then clears it).
    pub load_pending: bool,
    /// `document.open()` / `write()` on the frame document: everything written since the open
    /// (the document is parsed again from it on each write); None when not open.
    pub writing: Option<String>,
    /// The script realm (own JS world: window, globals, built-ins) that runs this document's
    /// own `<script>`s; 0 = none (a document without scripts, or scripts off). Set by the
    /// script side (`script::Script` makes and drops realms).
    pub realm: u32,
    /// The realm's scripts have not all run yet: the iframe's `load` waits for them.
    pub realm_busy: bool,
}

impl Frame {
    /// A frame document `root` loaded from `url` (`about:blank` / `about:srcdoc` / an address).
    pub fn new(root: NodeId, key: &str, url: &str) -> Frame {
        Frame { root, key: String::from(key), url: String::from(url), src_seen: String::new(), nav: None, referrer: String::new(), load_pending: true, writing: None, realm: 0, realm_busy: false }
    }
}

/// A navigation of a frame (`frame.contentWindow.location = ..`, a form or link aimed at it).
#[derive(Clone, Debug)]
pub struct FrameNav {
    pub url: String,
    /// `application/x-www-form-urlencoded` body of a form posted into the frame (POST)
    pub post: Option<Vec<u8>>,
    /// the document that started it (the request's referrer)
    pub referrer: String,
}

#[derive(Clone)]
pub struct Document {
    /// Attribute changes since the last restyle (cleared by the page).
    pub attr_log: Vec<AttrChange>,
    pub nodes: Vec<Node>,
    pub root: NodeId,
    /// Bumped on every tree / attribute / text change (restyle + relayout trigger).
    pub generation: u32,
    /// Bumped when only form state changed (value / checked): repaint, maybe relayout.
    pub form_generation: u32,
    pub quirks: bool,
    /// MUTDIAG (temporary): what bumped `generation` since the last take
    /// [detach, insert, set_attr, remove_attr, text, script]
    pub mut_diag: [u32; 6],
    pub mut_last: Vec<(u8, NodeId)>,
    /// Tree / text / form-state changes since the last restyle: (parent, node). With
    /// `attr_log` this lets the page restyle only what can have changed.
    pub struct_log: Vec<(NodeId, NodeId)>,
    /// A log overflowed: restyle fully.
    pub log_full: bool,
    /// Scroll position (left, top) of elements whose box scrolls its content (`overflow`
    /// other than visible). Kept here so it survives a relayout; the display list is built
    /// with these offsets. Only non-zero positions are stored.
    pub scroll: alloc::collections::BTreeMap<NodeId, (f32, f32)>,
    /// Bumped when `scroll` changes: a new display list is needed (no restyle, no layout).
    pub scroll_gen: u32,
    /// Embedded pages: iframe element -> its child document (same arena). Empty for most
    /// pages; an iframe not listed here still renders as the "not supported" card.
    pub frames: alloc::collections::BTreeMap<NodeId, Frame>,
    /// Bumped when the document's style sheets change: a `<style>` or a stylesheet `<link>`
    /// (or a subtree holding one) joins or leaves the document, the text inside a `<style>`
    /// changes, an attribute of one of them changes (web-speed-3 L1.5). Frame documents do
    /// not count (they are cascaded with their own sheets). The host compares it with the
    /// value its rule index was made at: a forced reflow takes the new rules at once.
    pub sheet_gen: u32,
    /// Elements with a `container-type` and their content box after the last layout (web-render V10): `@container`
    /// rules and `cq*` units are worked out against them. The host fills it (`layout::containers_of`).
    pub containers: alloc::collections::BTreeMap<NodeId, ContainerBox>,
}

/// A query container (V10): its content box, `container-type` (1 inline-size, 2 size) and `container-name`s.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerBox {
    pub w: f32,
    pub h: f32,
    pub kind: u8,
    pub names: Vec<String>,
}

impl Default for Document {
    fn default() -> Self {
        Document::new()
    }
}

impl Document {
    pub fn new() -> Document {
        let mut d = Document { attr_log: Vec::new(), nodes: Vec::new(), root: 0, generation: 0, form_generation: 0, quirks: false, mut_diag: [0; 6], mut_last: Vec::new(), struct_log: Vec::new(), log_full: false, scroll: alloc::collections::BTreeMap::new(), scroll_gen: 0, frames: alloc::collections::BTreeMap::new(), sheet_gen: 0, containers: alloc::collections::BTreeMap::new() };
        d.nodes.push(Node::new(NodeData::Document));
        d
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    /// Scroll position (left, top) of an element's box; (0, 0) when it was never scrolled.
    pub fn scroll_of(&self, id: NodeId) -> (f32, f32) {
        self.scroll.get(&id).copied().unwrap_or((0.0, 0.0))
    }

    /// Sets an element's scroll position (the caller clamps it to the box's scroll range).
    /// True when it changed.
    pub fn set_scroll(&mut self, id: NodeId, x: f32, y: f32) -> bool {
        let (x, y) = (if x > 0.5 { x } else { 0.0 }, if y > 0.5 { y } else { 0.0 });
        let old = self.scroll_of(id);
        if (old.0 - x) * (old.0 - x) < 0.01 && (old.1 - y) * (old.1 - y) < 0.01 {
            return false;
        }
        if x == 0.0 && y == 0.0 {
            self.scroll.remove(&id);
        } else {
            self.scroll.insert(id, (x, y));
        }
        self.scroll_gen = self.scroll_gen.wrapping_add(1);
        true
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id as usize]
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    pub fn element(&self, id: NodeId) -> Option<&Element> {
        self.nodes.get(id as usize).and_then(|n| n.element())
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        self.nodes.get_mut(id as usize).and_then(|n| n.element_mut())
    }

    pub fn tag(&self, id: NodeId) -> &str {
        self.element(id).map(|e| e.name.as_str()).unwrap_or("")
    }

    pub fn is_tag(&self, id: NodeId, name: &str) -> bool {
        self.element(id).map(|e| e.name == name).unwrap_or(false)
    }

    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.element(id).and_then(|e| e.attr(name))
    }

    fn push(&mut self, data: NodeData) -> NodeId {
        self.nodes.push(Node::new(data));
        (self.nodes.len() - 1) as NodeId
    }

    pub fn create_element(&mut self, name: &str) -> NodeId {
        self.push(NodeData::Element(Element::new(name)))
    }

    pub fn create_element_with(&mut self, mut e: Element) -> NodeId {
        // keep the id / class caches in sync with the attributes
        e.refresh_cache("id");
        e.refresh_cache("class");
        self.push(NodeData::Element(e))
    }

    pub fn create_text(&mut self, text: &str) -> NodeId {
        self.push(NodeData::Text(String::from(text)))
    }

    pub fn create_comment(&mut self, text: &str) -> NodeId {
        self.push(NodeData::Comment(String::from(text)))
    }

    pub fn create_fragment(&mut self) -> NodeId {
        self.push(NodeData::Fragment)
    }

    /// Creates a detached `Document` node (a frame's child document root).
    pub fn create_document(&mut self) -> NodeId {
        self.push(NodeData::Document)
    }

    pub fn create_doctype(&mut self, text: &str) -> NodeId {
        self.push(NodeData::Doctype(String::from(text)))
    }

    /// Unlinks `id` from its parent (it keeps its own subtree).
    pub fn detach(&mut self, id: NodeId) {
        let (parent, prev, next) = {
            let n = &self.nodes[id as usize];
            (n.parent, n.prev, n.next)
        };
        if parent == NONE {
            return;
        }
        if self.sheets_touched(parent, id) {
            self.sheet_gen = self.sheet_gen.wrapping_add(1);
        }
        if prev != NONE {
            self.nodes[prev as usize].next = next;
        } else {
            self.nodes[parent as usize].first_child = next;
        }
        if next != NONE {
            self.nodes[next as usize].prev = prev;
        } else {
            self.nodes[parent as usize].last_child = prev;
        }
        let n = &mut self.nodes[id as usize];
        n.parent = NONE;
        n.prev = NONE;
        n.next = NONE;
        self.struct_change(parent, id);
        self.touch(0, id);
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        if parent == child || self.is_ancestor(child, parent) {
            return;
        }
        self.detach(child);
        let last = self.nodes[parent as usize].last_child;
        {
            let c = &mut self.nodes[child as usize];
            c.parent = parent;
            c.prev = last;
            c.next = NONE;
        }
        if last != NONE {
            self.nodes[last as usize].next = child;
        } else {
            self.nodes[parent as usize].first_child = child;
        }
        self.nodes[parent as usize].last_child = child;
        self.struct_change(parent, child);
        self.touch(1, child);
        if self.sheets_touched(parent, child) {
            self.sheet_gen = self.sheet_gen.wrapping_add(1);
        }
    }

    /// Inserts `child` before `before` (NONE = append).
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, before: NodeId) {
        if before == NONE || self.nodes[before as usize].parent != parent {
            self.append_child(parent, child);
            return;
        }
        if child == before || parent == child || self.is_ancestor(child, parent) {
            return;
        }
        self.detach(child);
        let prev = self.nodes[before as usize].prev;
        {
            let c = &mut self.nodes[child as usize];
            c.parent = parent;
            c.prev = prev;
            c.next = before;
        }
        self.nodes[before as usize].prev = child;
        if prev != NONE {
            self.nodes[prev as usize].next = child;
        } else {
            self.nodes[parent as usize].first_child = child;
        }
        self.struct_change(parent, child);
        self.touch(1, child);
        if self.sheets_touched(parent, child) {
            self.sheet_gen = self.sheet_gen.wrapping_add(1);
        }
    }

    /// `node` under `parent` is part of the document's style sheets (L1.5, `sheet_gen`): a
    /// `<style>` or a stylesheet `<link>`, a subtree holding one, or text inside a `<style>`,
    /// in the main document (a frame's document has its own sheets).
    fn sheets_touched(&self, parent: NodeId, node: NodeId) -> bool {
        if parent == NONE || parent as usize >= self.nodes.len() || node as usize >= self.nodes.len() {
            return false;
        }
        if self.is_tag(parent, "style") || self.is_sheet_node(node) {
            return self.top_of(parent) == self.root;
        }
        // a subtree that holds one (walked only when it is in the document)
        self.nodes[node as usize].first_child != NONE && self.top_of(parent) == self.root && self.descendants(node).any(|d| self.is_sheet_node(d))
    }

    /// A `<style>` or a `<link rel=stylesheet>` element.
    fn is_sheet_node(&self, n: NodeId) -> bool {
        match self.element(n) {
            Some(e) if e.name == "style" => true,
            Some(e) if e.name == "link" => e.attr("rel").map(|r| r.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case("stylesheet"))).unwrap_or(false),
            _ => false,
        }
    }

    /// An attribute that decides what a `<style>` / `<link>` adds to the sheets changed.
    fn sheet_attr_changed(&mut self, id: NodeId, name: &str) {
        let hit = match self.element(id) {
            Some(e) if e.name == "style" => true,
            Some(e) if e.name == "link" => matches!(name, "rel" | "href" | "media" | "disabled" | "type") && (name == "rel" || self.is_sheet_node(id)),
            _ => false,
        };
        if hit && self.top_of(id) == self.root {
            self.sheet_gen = self.sheet_gen.wrapping_add(1);
        }
    }

    /// True if `a` is `b` or an ancestor of `b`.
    pub fn is_ancestor(&self, a: NodeId, b: NodeId) -> bool {
        let mut cur = b;
        let mut guard = 0;
        while cur != NONE && guard < 100_000 {
            if cur == a {
                return true;
            }
            cur = self.nodes[cur as usize].parent;
            guard += 1;
        }
        false
    }

    pub fn remove_children(&mut self, parent: NodeId) {
        while self.nodes[parent as usize].first_child != NONE {
            let c = self.nodes[parent as usize].first_child;
            self.detach(c);
        }
    }

    pub fn children(&self, parent: NodeId) -> Children<'_> {
        Children { doc: self, cur: self.nodes[parent as usize].first_child }
    }

    pub fn element_children(&self, parent: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(parent).filter(move |&c| self.nodes[c as usize].is_element())
    }

    /// Pre-order walk of the subtree under `root` (not including `root`).
    pub fn descendants(&self, root: NodeId) -> Descendants<'_> {
        Descendants { doc: self, root, cur: root, started: false }
    }

    pub fn parent_element(&self, id: NodeId) -> NodeId {
        let p = self.nodes[id as usize].parent;
        if p != NONE && self.nodes[p as usize].is_element() {
            p
        } else {
            NONE
        }
    }

    pub fn prev_element(&self, id: NodeId) -> NodeId {
        let mut c = self.nodes[id as usize].prev;
        while c != NONE {
            if self.nodes[c as usize].is_element() {
                return c;
            }
            c = self.nodes[c as usize].prev;
        }
        NONE
    }

    pub fn next_element(&self, id: NodeId) -> NodeId {
        let mut c = self.nodes[id as usize].next;
        while c != NONE {
            if self.nodes[c as usize].is_element() {
                return c;
            }
            c = self.nodes[c as usize].next;
        }
        NONE
    }

    /// Bumps `generation` (restyle + relayout) and records why (MUTDIAG, temporary).
    pub fn touch(&mut self, kind: u8, id: NodeId) {
        self.generation = self.generation.wrapping_add(1);
        // text / form state: the node's own style (and its parent's, :empty) may change
        if kind >= 4 && (id as usize) < self.nodes.len() {
            let p = self.nodes[id as usize].parent;
            self.struct_change(p, id);
        }
        self.mut_diag[kind as usize] += 1;
        if self.mut_last.len() >= 6 {
            self.mut_last.remove(0);
        }
        self.mut_last.push((kind, id));
    }

    pub fn struct_change(&mut self, parent: NodeId, node: NodeId) {
        if self.struct_log.len() < STRUCT_LOG_MAX {
            self.struct_log.push((parent, node));
        } else {
            self.log_full = true;
        }
    }

    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) {
        if let Some(e) = self.element_mut(id) {
            let old = e.attr(name).map(String::from);
            e.set_attr(name, value);
            if name == "value" && e.value.is_none() {
                // default value changes while the field is untouched
            }
            self.touch(2, id);
            if self.attr_log.len() < ATTR_LOG_MAX {
                self.attr_log.push(AttrChange { node: id, name: String::from(name), old, new: Some(String::from(value)) });
            } else {
                self.log_full = true;
            }
            self.sheet_attr_changed(id, name);
        }
    }

    pub fn remove_attr(&mut self, id: NodeId, name: &str) {
        if let Some(e) = self.element_mut(id) {
            let old = e.attr(name).map(String::from);
            if e.remove_attr(name) {
                self.touch(3, id);
                if self.attr_log.len() < ATTR_LOG_MAX {
                    self.attr_log.push(AttrChange { node: id, name: String::from(name), old, new: None });
                } else {
                    self.log_full = true;
                }
                self.sheet_attr_changed(id, name);
            }
        }
    }

    pub fn set_text(&mut self, id: NodeId, text: &str) {
        if let NodeData::Text(t) | NodeData::Comment(t) = &mut self.nodes[id as usize].data {
            *t = String::from(text);
            self.touch(4, id);
            self.text_in_sheet(id);
        }
    }

    /// The text of a `<style>` changed (L1.5, `sheet_gen`).
    fn text_in_sheet(&mut self, id: NodeId) {
        let p = self.nodes[id as usize].parent;
        if p != NONE && self.is_tag(p, "style") && self.top_of(p) == self.root {
            self.sheet_gen = self.sheet_gen.wrapping_add(1);
        }
    }

    /// `textContent` of a node.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        match &self.nodes[id as usize].data {
            NodeData::Text(t) | NodeData::Comment(t) => out.push_str(t),
            _ => {
                for d in self.descendants(id) {
                    if let NodeData::Text(t) = &self.nodes[d as usize].data {
                        out.push_str(t);
                    }
                }
            }
        }
        out
    }

    /// Replaces the children of `id` with one text node.
    pub fn set_text_content(&mut self, id: NodeId, text: &str) {
        match &mut self.nodes[id as usize].data {
            NodeData::Text(t) | NodeData::Comment(t) => {
                *t = String::from(text);
                self.touch(4, id);
                self.text_in_sheet(id);
            }
            _ => {
                self.remove_children(id);
                if !text.is_empty() {
                    let t = self.create_text(text);
                    self.append_child(id, t);
                }
                self.touch(4, id);
            }
        }
    }

    pub fn document_element(&self) -> NodeId {
        self.doc_element_of(self.root)
    }

    /// The document element (first element child) of a `Document` / `Fragment` node. Used
    /// for the main document (`self.root`) and for each frame's child document.
    pub fn doc_element_of(&self, root: NodeId) -> NodeId {
        if root == NONE {
            return NONE;
        }
        self.element_children(root).next().unwrap_or(NONE)
    }

    pub fn find_child_tag(&self, parent: NodeId, tag: &str) -> NodeId {
        if parent == NONE {
            return NONE;
        }
        self.element_children(parent).find(|&c| self.is_tag(c, tag)).unwrap_or(NONE)
    }

    pub fn head(&self) -> NodeId {
        self.head_of(self.root)
    }

    pub fn body(&self) -> NodeId {
        self.body_of(self.root)
    }

    /// `<head>` of the document rooted at `root` (the main one or a frame's).
    pub fn head_of(&self, root: NodeId) -> NodeId {
        self.find_child_tag(self.doc_element_of(root), "head")
    }

    /// `<body>` (or `<frameset>`) of the document rooted at `root`.
    pub fn body_of(&self, root: NodeId) -> NodeId {
        let html = self.doc_element_of(root);
        let b = self.find_child_tag(html, "body");
        if b != NONE {
            b
        } else {
            self.find_child_tag(html, "frameset")
        }
    }

    /// True for a `Document` node (the main document or a frame's).
    pub fn is_document(&self, id: NodeId) -> bool {
        matches!(self.nodes.get(id as usize).map(|n| &n.data), Some(NodeData::Document))
    }

    /// The top of the tree `id` is in (a Document node when it is in a document; the node
    /// itself or a detached ancestor otherwise).
    pub fn top_of(&self, id: NodeId) -> NodeId {
        if id == NONE || id as usize >= self.nodes.len() {
            return NONE;
        }
        let mut c = id;
        let mut guard = 0;
        loop {
            let p = self.nodes[c as usize].parent;
            if p == NONE || guard > 100_000 {
                return c;
            }
            c = p;
            guard += 1;
        }
    }

    /// The Document node whose tree holds `id` (the main document or a frame's), NONE for a
    /// detached node.
    pub fn doc_of(&self, id: NodeId) -> NodeId {
        let t = self.top_of(id);
        if t != NONE && self.is_document(t) {
            t
        } else {
            NONE
        }
    }

    /// `ownerDocument`: the document `id` is in, the main document for a detached node (all
    /// nodes a script creates come from the main document).
    pub fn owner_doc(&self, id: NodeId) -> NodeId {
        let d = self.doc_of(id);
        if d == NONE {
            self.root
        } else {
            d
        }
    }

    /// The `<iframe>` whose child document is `root` (NONE for the main document / unknown).
    pub fn frame_owner(&self, root: NodeId) -> NodeId {
        if root == self.root || self.frames.is_empty() {
            return NONE;
        }
        self.frames.iter().find(|(_, f)| f.root == root).map(|(&i, _)| i).unwrap_or(NONE)
    }

    /// The element whose parent is a Document node (`:root`, the root font size).
    pub fn is_root_element(&self, el: NodeId) -> bool {
        let p = self.nodes[el as usize].parent;
        p != NONE && (p == self.root || self.is_document(p))
    }

    pub fn first_by_tag(&self, root: NodeId, tag: &str) -> NodeId {
        self.descendants(root).find(|&d| self.is_tag(d, tag)).unwrap_or(NONE)
    }

    pub fn get_element_by_id(&self, id: &str) -> NodeId {
        if id.is_empty() {
            return NONE;
        }
        self.descendants(self.root)
            .find(|&d| self.element(d).map(|e| e.id == id).unwrap_or(false))
            .unwrap_or(NONE)
    }

    pub fn title(&self) -> String {
        self.title_of(self.root)
    }

    /// `document.title` of the document rooted at `root`.
    pub fn title_of(&self, root: NodeId) -> String {
        let t = self.first_by_tag(root, "title");
        if t == NONE {
            return String::new();
        }
        collapse_ws(&self.text_content(t))
    }

    /// The element with this id in the document rooted at `root`.
    pub fn get_element_by_id_in(&self, root: NodeId, id: &str) -> NodeId {
        if root == self.root {
            return self.get_element_by_id(id);
        }
        if id.is_empty() || root == NONE {
            return NONE;
        }
        self.descendants(root).find(|&d| self.element(d).map(|e| e.id == id).unwrap_or(false)).unwrap_or(NONE)
    }

    /// True if the node is attached under the document, or under the document of a frame
    /// whose `<iframe>` is (frames nest).
    pub fn is_connected(&self, id: NodeId) -> bool {
        let mut t = self.top_of(id);
        for _ in 0..8 {
            if t == self.root {
                return true;
            }
            if t == NONE || self.frames.is_empty() {
                return false;
            }
            let owner = self.frame_owner(t);
            if owner == NONE {
                return false;
            }
            t = self.top_of(owner);
        }
        false
    }

    /// Deep (or shallow) copy of a subtree; the copy is detached.
    pub fn clone_node(&mut self, id: NodeId, deep: bool) -> NodeId {
        let mut n = Node::new(self.nodes[id as usize].data.clone());
        n.js = 0;
        self.nodes.push(n);
        let copy = (self.nodes.len() - 1) as NodeId;
        if deep {
            let kids: Vec<NodeId> = self.children(id).collect();
            for k in kids {
                let c = self.clone_node(k, true);
                self.append_child(copy, c);
            }
        }
        copy
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
}

pub fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

pub struct Children<'a> {
    doc: &'a Document,
    cur: NodeId,
}

impl<'a> Iterator for Children<'a> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        if self.cur == NONE {
            return None;
        }
        let c = self.cur;
        self.cur = self.doc.nodes[c as usize].next;
        Some(c)
    }
}

pub struct Descendants<'a> {
    doc: &'a Document,
    root: NodeId,
    cur: NodeId,
    started: bool,
}

impl<'a> Iterator for Descendants<'a> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let nodes = &self.doc.nodes;
        if !self.started {
            self.started = true;
            let f = nodes[self.root as usize].first_child;
            if f == NONE {
                return None;
            }
            self.cur = f;
            return Some(f);
        }
        let mut c = self.cur;
        if c == NONE {
            return None;
        }
        let f = nodes[c as usize].first_child;
        if f != NONE {
            self.cur = f;
            return Some(f);
        }
        loop {
            if c == self.root {
                self.cur = NONE;
                return None;
            }
            let nx = nodes[c as usize].next;
            if nx != NONE {
                self.cur = nx;
                return Some(nx);
            }
            c = nodes[c as usize].parent;
            if c == NONE {
                self.cur = NONE;
                return None;
            }
        }
    }
}

// ---- serialization (innerHTML / outerHTML) ----

pub fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "source" | "track" | "wbr" | "param" | "keygen"
    )
}

fn escape_into(s: &str, attr: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' if !attr => out.push_str("&lt;"),
            '>' if !attr => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            c => out.push(c),
        }
    }
}

impl Document {
    pub fn serialize_into(&self, id: NodeId, out: &mut String) {
        match &self.nodes[id as usize].data {
            NodeData::Text(t) => {
                let raw = {
                    let p = self.parent_element(id);
                    p != NONE && matches!(self.tag(p), "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" | "noscript")
                };
                if raw {
                    out.push_str(t);
                } else {
                    escape_into(t, false, out);
                }
            }
            NodeData::Comment(t) => {
                out.push_str("<!--");
                out.push_str(t);
                out.push_str("-->");
            }
            NodeData::Doctype(t) => {
                out.push_str("<!DOCTYPE ");
                out.push_str(t);
                out.push('>');
            }
            NodeData::Document | NodeData::Fragment => self.serialize_children(id, out),
            NodeData::Element(e) => {
                out.push('<');
                out.push_str(&e.name);
                for (k, v) in &e.attrs {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    escape_into(v, true, out);
                    out.push('"');
                }
                out.push('>');
                if is_void(&e.name) {
                    return;
                }
                self.serialize_children(id, out);
                out.push_str("</");
                out.push_str(&e.name);
                out.push('>');
            }
        }
    }

    pub fn serialize_children(&self, id: NodeId, out: &mut String) {
        let mut c = self.nodes[id as usize].first_child;
        while c != NONE {
            self.serialize_into(c, out);
            c = self.nodes[c as usize].next;
        }
    }

    pub fn inner_html(&self, id: NodeId) -> String {
        let mut s = String::new();
        self.serialize_children(id, &mut s);
        s
    }

    pub fn outer_html(&self, id: NodeId) -> String {
        let mut s = String::new();
        self.serialize_into(id, &mut s);
        s
    }
}

#[cfg(test)]
mod sheet_gen_tests {
    use super::*;

    fn page() -> Document {
        crate::html::parse("<html><head><style>.a{color:red}</style><link rel=stylesheet href=x.css></head><body><div id=d><p>x</p></div></body></html>")
    }

    /// Every change of the document's style sheets bumps `sheet_gen`; other changes, detached
    /// trees and frame documents do not (web-speed-3 L1.5).
    #[test]
    fn sheet_gen_follows_the_document_style_sheets() {
        let mut d = page();
        let style = d.first_by_tag(d.root, "style");
        let link = d.first_by_tag(d.root, "link");
        let div = d.get_element_by_id("d");
        let head = d.head_of(d.root);
        let mut g = d.sheet_gen;
        let mut bumped = |d: &Document, what: &str, yes: bool| {
            assert_eq!(d.sheet_gen != g, yes, "{}", what);
            g = d.sheet_gen;
        };
        // not style sheets
        d.set_attr(div, "class", "a");
        bumped(&d, "class on a div", false);
        let t = d.create_text("y");
        d.append_child(div, t);
        bumped(&d, "text in a div", false);
        let p = d.first_by_tag(div, "p");
        d.detach(p);
        bumped(&d, "a <p> removed", false);
        // a detached tree with a <style> in it: only when it joins the document
        let wrap = d.create_element("div");
        let s2 = d.create_element("style");
        let st = d.create_text(".b{color:blue}");
        d.append_child(s2, st);
        d.append_child(wrap, s2);
        bumped(&d, "a detached tree built", false);
        d.append_child(div, wrap);
        bumped(&d, "a subtree with a <style> joins", true);
        d.detach(wrap);
        bumped(&d, "the subtree leaves", true);
        // text inside a <style>: added, changed, the element's text replaced, removed
        let t2 = d.create_text(".c{color:green}");
        d.append_child(style, t2);
        bumped(&d, "text appended into a <style>", true);
        d.set_text(t2, ".c{color:lime}");
        bumped(&d, "the text node of a <style> changed", true);
        d.set_text_content(style, ".a{color:navy}");
        bumped(&d, "textContent of a <style>", true);
        let first = d.node(style).first_child;
        d.detach(first);
        bumped(&d, "the text of a <style> removed", true);
        // attributes of the sheet elements
        d.set_attr(link, "media", "print");
        bumped(&d, "media of a stylesheet <link>", true);
        d.set_attr(link, "data-x", "1");
        bumped(&d, "data-x of a <link>", false);
        d.set_attr(link, "rel", "preload");
        bumped(&d, "rel of a <link> changed", true);
        d.set_attr(link, "href", "y.css");
        bumped(&d, "href of a preload <link>", false);
        d.set_attr(link, "rel", "stylesheet");
        bumped(&d, "rel back to stylesheet", true);
        d.remove_attr(link, "media");
        bumped(&d, "media removed", true);
        d.set_attr(style, "media", "screen");
        bumped(&d, "media of a <style>", true);
        // new elements in the head
        let l2 = d.create_element("link");
        d.set_attr(l2, "rel", "stylesheet");
        d.set_attr(l2, "href", "z.css");
        bumped(&d, "a detached link set up", false);
        d.insert_before(head, l2, link);
        bumped(&d, "a stylesheet <link> inserted", true);
        let l3 = d.create_element("link");
        d.set_attr(l3, "rel", "icon");
        d.append_child(head, l3);
        bumped(&d, "an icon <link>", false);
        d.detach(style);
        bumped(&d, "a <style> removed", true);
    }

    #[test]
    fn frame_documents_do_not_count() {
        let mut d = page();
        let g = d.sheet_gen;
        // a frame's document: its own Document node in the same arena
        let froot = crate::html::parse_child_document(&mut d, "<html><head><style>.f{}</style></head><body></body></html>");
        let fhead = d.head_of(froot);
        let s = d.create_element("style");
        d.append_child(fhead, s);
        let t = d.create_text(".g{}");
        d.append_child(s, t);
        assert_eq!(d.sheet_gen, g, "a frame document's styles are not the page's");
    }
}
