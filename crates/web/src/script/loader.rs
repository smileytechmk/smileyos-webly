//! Runs the scripts of a freshly parsed page in document order.
//!
//! The host (Webly, the host examples) owns the network: it asks `wanted()` which
//! script files to fetch, hands the bodies back with `arrived()` and calls
//! `run_ready()` every frame. Classic scripts run in order (`async` ones as soon as
//! they arrive, once the not-async scripts before them ran); when all ran,
//! `DOMContentLoaded` and `load` fire.
//!
//! Module scripts are not supported yet: `type=module` is skipped and `nomodule`
//! fallbacks run instead (they exist for browsers without modules).

use alloc::string::String;
use alloc::vec::Vec;

use super::{PageCtx, Script};
use crate::dom::{Document, NodeId};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum St {
    /// external, not requested yet
    Queued,
    /// external, being fetched
    Fetching,
    /// source ready
    Ready,
    Ran,
    /// fetch failed / skipped
    Failed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Classic,
    /// type=module (the module loader fetches it and its imports)
    Module,
    /// type=importmap
    ImportMap,
}

pub struct Item {
    pub node: NodeId,
    pub url: Option<String>,
    pub text: Option<String>,
    pub asynch: bool,
    pub st: St,
    pub kind: Kind,
}

pub struct Loader {
    pub items: Vec<Item>,
    /// next in-order script to run
    next: usize,
    pub loaded_fired: bool,
    claimed: bool,
    /// bytes of script source received
    pub bytes: usize,
    /// scripts that could not be loaded
    pub failed: u32,
    /// no document events when done (a worker's script: no DOMContentLoaded / load)
    quiet: bool,
}

/// Total script source a page may load. (The embedder also checks free memory before it
/// hands a script over: these only stop absurd pages.)
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024 * 1024;
/// One script file, unpacked. Was 3 MB: Facebook's two-step page ships one of 923 KB
/// gzipped that unpacks to more, and stayed blank without it (10-03); then 8 MB, and its
/// next bundle (3.57 MB gzipped) was over that. Since functions compile on their first
/// call (10-11) a big file costs little more than its own size.
pub const MAX_SCRIPT_FILE: usize = 16 * 1024 * 1024;

fn kind_of(doc: &Document, n: NodeId) -> Option<Kind> {
    let e = doc.element(n)?;
    match e.attr("type").map(|t| t.trim().to_ascii_lowercase()) {
        None => Some(Kind::Classic),
        Some(t) if t.is_empty() || t.contains("javascript") || t.contains("ecmascript") || t == "text/jscript" => Some(Kind::Classic),
        Some(t) if t == "module" => Some(Kind::Module),
        Some(t) if t == "importmap" => Some(Kind::ImportMap),
        _ => None,
    }
}

impl Loader {
    /// Collects the page's `<script>` elements (document order).
    pub fn collect(doc: &Document, base: &str) -> Loader {
        Self::collect_in(doc, doc.root, base)
    }

    /// Collects the `<script>` elements of the document rooted at `root` (a frame's document
    /// for the frame's own realm; frames inside it are separate documents and not walked).
    pub fn collect_in(doc: &Document, root: NodeId, base: &str) -> Loader {
        let mut items = Vec::new();
        for n in doc.descendants(root) {
            if !doc.is_tag(n, "script") {
                continue;
            }
            let Some(kind) = kind_of(doc, n) else { continue };
            let e = doc.element(n).unwrap();
            // we support modules, so the legacy fallback is skipped (like browsers do)
            if kind == Kind::Classic && e.has_attr("nomodule") {
                continue;
            }
            let src = e.attr("src").map(|s| s.trim()).filter(|s| !s.is_empty());
            match (kind, src) {
                (Kind::Classic, Some(src)) => items.push(Item { node: n, url: Some(crate::url::resolve(base, src)), text: None, asynch: e.has_attr("async"), st: St::Queued, kind }),
                (Kind::Module, Some(src)) => items.push(Item { node: n, url: Some(crate::url::resolve(base, src)), text: None, asynch: false, st: St::Ready, kind }),
                (Kind::ImportMap, Some(_)) => {}
                (_, None) => {
                    let t = doc.text_content(n);
                    if t.trim().is_empty() {
                        continue;
                    }
                    items.push(Item { node: n, url: None, text: Some(t), asynch: false, st: St::Ready, kind });
                }
            }
        }
        Loader { items, next: 0, loaded_fired: false, claimed: false, bytes: 0, failed: 0, quiet: false }
    }

    /// One script of no element: a worker's (`url` to load, or its `text`); no document
    /// events when it ran.
    pub fn single(url: Option<String>, text: Option<String>, module: bool) -> Loader {
        let kind = if module { Kind::Module } else { Kind::Classic };
        let st = if text.is_some() || module { St::Ready } else { St::Queued };
        let items = alloc::vec![Item { node: crate::dom::NONE, url, text, asynch: false, st, kind }];
        Loader { items, next: 0, loaded_fired: false, claimed: false, bytes: 0, failed: 0, quiet: true }
    }

    /// External scripts to request now (index, url); marks them as fetching.
    pub fn wanted(&mut self, max_parallel: usize) -> Vec<(usize, String)> {
        let mut active = self.items.iter().filter(|i| i.st == St::Fetching).count();
        let mut out = Vec::new();
        for (k, it) in self.items.iter_mut().enumerate() {
            if active >= max_parallel {
                break;
            }
            if it.st == St::Queued {
                it.st = St::Fetching;
                active += 1;
                out.push((k, it.url.clone().unwrap_or_default()));
            }
        }
        out
    }

    /// Script file `idx` arrived (`None` = failed).
    pub fn arrived(&mut self, idx: usize, body: Option<String>) {
        let Some(it) = self.items.get_mut(idx) else { return };
        match body {
            Some(b) if self.bytes + b.len() <= MAX_SCRIPT_BYTES => {
                self.bytes += b.len();
                it.text = Some(b);
                it.st = St::Ready;
            }
            _ => it.st = St::Failed,
        }
    }

    pub fn pending(&self) -> usize {
        self.items.iter().filter(|i| matches!(i.st, St::Queued | St::Fetching | St::Ready)).count()
    }

    pub fn done(&self) -> bool {
        self.loaded_fired
    }

    /// Runs what can run. Returns the number of scripts executed.
    /// `log` gets (url-or-"inline", bytes, ok) for each script.
    pub fn run_ready(&mut self, script: &mut Script, doc: &mut Document, ctx: &PageCtx, log: &mut dyn FnMut(&str, usize, bool)) -> usize {
        let mut ran = 0;
        if !self.claimed {
            // parser-inserted scripts belong to the loader (moving one must not run it)
            self.claimed = true;
            for it in &self.items {
                script.mark_ran(it.node);
            }
        }
        // async scripts: as soon as they are ready - but never before a script that is not
        // async and stands earlier in the page. A browser has run those before it even
        // sees the async tag; pages rely on it (Facebook's small "which script tags have
        // loaded" listener stands before its bundles: with the bundles coming from the
        // cache first, it missed their `load` events and the page waited for ever, 10-03).
        let first_waiting = self.items.iter().position(|i| !i.asynch && !matches!(i.st, St::Ran | St::Failed)).unwrap_or(self.items.len());
        for k in 0..first_waiting.min(self.items.len()) {
            if self.items[k].asynch && self.items[k].st == St::Ready {
                let big = self.items[k].text.as_ref().map(|t| t.len() > 16 * 1024).unwrap_or(false);
                ran += self.exec(k, script, doc, ctx, log);
                if big {
                    return ran;
                }
            }
        }
        while self.next < self.items.len() {
            let k = self.next;
            match self.items[k].st {
                St::Ran | St::Failed => {
                    if self.items[k].st == St::Failed {
                        self.failed += 1;
                        let n = self.items[k].node;
                        if n != crate::dom::NONE {
                            script.with(doc, ctx, |vm| {
                                let w = super::wrap(vm, n);
                                Script::call_global(vm, "__fireSimple", &[w, super::str_val("error")]);
                            });
                        }
                    }
                    self.items[k].st = St::Ran;
                    self.next += 1;
                }
                St::Ready if !self.items[k].asynch => {
                    let big = self.items[k].text.as_ref().map(|t| t.len() > 16 * 1024).unwrap_or(false);
                    ran += self.exec(k, script, doc, ctx, log);
                    self.next += 1;
                    // a big script took its frame: let the browser draw / download first
                    if big {
                        return ran;
                    }
                }
                St::Ready => self.next += 1, // async ran above
                _ => break,
            }
            // keep a frame responsive: at most a few big scripts per call
            if ran >= 4 {
                return ran;
            }
        }
        let async_waiting = self.items.iter().any(|i| i.asynch && matches!(i.st, St::Queued | St::Fetching | St::Ready));
        // module scripts are deferred: DOMContentLoaded waits for them
        if self.next >= self.items.len() && !self.loaded_fired && !async_waiting && script.modules_pending() == 0 {
            self.loaded_fired = true;
            if !self.quiet {
                script.fire_loaded(doc, ctx);
            }
        }
        ran
    }

    fn exec(&mut self, k: usize, script: &mut Script, doc: &mut Document, ctx: &PageCtx, log: &mut dyn FnMut(&str, usize, bool)) -> usize {
        let it = &mut self.items[k];
        let src = it.text.take().unwrap_or_default();
        it.st = St::Ran;
        let node = it.node;
        let name = it.url.clone().unwrap_or_else(|| String::from("inline"));
        let kind = it.kind;
        match kind {
            Kind::Module => {
                let url = it.url.clone();
                let text = if url.is_none() { Some(src.as_str()) } else { None };
                script.start_module(doc, ctx, node, url.as_deref(), text);
                log(&alloc::format!("module {}", name), src.len(), true);
                return 1;
            }
            Kind::ImportMap => {
                script.import_map(doc, ctx, &src);
                log("importmap", src.len(), true);
                return 1;
            }
            Kind::Classic => {}
        }
        let ok = script.run_script(doc, ctx, &src, &name, node);
        log(&name, src.len(), ok);
        if it_is_external(&self.items[k]) && node != crate::dom::NONE {
            script.with(doc, ctx, |vm| {
                let w = super::wrap(vm, node);
                Script::call_global(vm, "__fireSimple", &[w, super::str_val("load")]);
            });
        }
        1
    }
}

fn it_is_external(it: &Item) -> bool {
    it.url.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn now() -> f64 {
        0.0
    }

    /// What a page can see of its address, base and window: a world made for another address and then
    /// rebound (`Script::rebind`) must answer like one made for the page.
    #[test]
    fn rebound_world_equals_a_fresh_one() {
        const HTML: &str = "<html><head><base href='https://b.test/files/'><title>t</title></head><body><a id=a href='x/y.html'>l</a><img id=i src='p.png'><form id=f action='send'></form></body></html>";
        const ASK: &str = "var u = new URL('rel?k=1', document.baseURI); \
            window.out = [location.href, location.origin, location.protocol, location.host, location.hostname, location.port, location.pathname, location.search, location.hash, \
            String(location), document.URL, document.documentURI, document.baseURI, document.domain, typeof document.referrer, self.origin, window.origin, \
            innerWidth, innerHeight, outerWidth, screen.width, screen.availHeight, document.documentElement.clientWidth, \
            document.getElementById('a').href, document.getElementById('i').src, document.getElementById('f').action, u.href, \
            URL.createObjectURL(new Blob(['x'])).split('/').slice(0, 3).join('/'), window === top, window === parent, history.length, \
            typeof performance.timeOrigin, performance.now() >= 0].join(' | ');";
        fn answers(mut s: Script, url: &str, base: &str) -> String {
            let mut doc = crate::html::parse(HTML);
            let ctx = PageCtx { layout: None, styles: None, viewport: (1000.0, 700.0), scroll: (0.0, 0.0), now: 0.0, reflow: None, style_key: 0 };
            assert!(s.run_script(&mut doc, &ctx, ASK, url, crate::dom::NONE), "the script ran");
            let _ = base;
            s.run_script(&mut doc, &ctx, "document.title = window.out;", "check", crate::dom::NONE);
            doc.descendants(doc.root).find(|&n| doc.is_tag(n, "title")).map(|n| doc.text_content(n)).unwrap_or_default()
        }
        let (url, base) = ("https://b.test:8443/dir/page.html?q=1#top", "https://b.test/files/");
        let fresh = answers(Script::new(url, base, (1000.0, 700.0), now), url, base);
        let mut ahead = Script::new("http://a.test/asked/first", "http://a.test/asked/first", (640.0, 480.0), now);
        ahead.rebind(url, base, (1000.0, 700.0));
        let rebound = answers(ahead, url, base);
        assert!(fresh.contains("https://b.test:8443/dir/page.html?q=1#top") && fresh.contains("1000"), "the answers hold the page's address and width: {}", fresh);
        assert!(!rebound.contains("a.test") && !rebound.contains("640"), "nothing of the first address or window is left: {}", rebound);
        assert_eq!(fresh, rebound);
    }

    #[test]
    fn async_script_waits_for_the_scripts_before_it() {
        // the bundle (async) is ready first - from a cache - but the plain script that stands
        // before it in the page must still run first: it listens for the bundle's `load`
        let mut doc = crate::html::parse("<html><head><script src='listen.js'></script><script async src='bundle.js'></script><script>window.order.push('inline')</script></head><body></body></html>");
        let mut s = Script::new("http://t/", "http://t/", (800.0, 600.0), now);
        let ctx = PageCtx { layout: None, styles: None, viewport: (800.0, 600.0), scroll: (0.0, 0.0), now: 0.0, reflow: None, style_key: 0 };
        s.run_script(&mut doc, &ctx, "window.order = []; window.loads = 0;", "setup", crate::dom::NONE);
        let mut ld = Loader::collect(&doc, "http://t/");
        let want: Vec<(usize, String)> = ld.wanted(4);
        assert_eq!(want.len(), 2);
        let mut ran: Vec<String> = Vec::new();
        ld.arrived(1, Some("window.order.push('bundle')".to_string()));
        for _ in 0..3 {
            ld.run_ready(&mut s, &mut doc, &ctx, &mut |name, _, _| ran.push(name.to_string()));
        }
        assert!(ran.is_empty(), "the async script ran before the script in front of it: {:?}", ran);
        ld.arrived(0, Some("window.order.push('listen'); document.querySelectorAll('script[async]')[0].addEventListener('load', function () { window.loads++; });".to_string()));
        for _ in 0..4 {
            ld.run_ready(&mut s, &mut doc, &ctx, &mut |name, _, _| ran.push(name.to_string()));
        }
        assert_eq!(ran.len(), 3, "{:?}", ran);
        assert_eq!(ran[0], "http://t/listen.js");
        assert!(ld.done());
        s.run_script(&mut doc, &ctx, "document.title = window.order.join(',') + ' loads ' + window.loads;", "check", crate::dom::NONE);
        let title = doc.descendants(doc.root).find(|&n| doc.is_tag(n, "title")).map(|n| doc.text_content(n)).unwrap_or_default();
        assert!(title.starts_with("listen,") && title.ends_with(" loads 1"), "{}", title);
    }
}
