# Webly

Webly is an embeddable Rust browser with its own HTML parser, CSS cascade, layout, renderer, DOM and JavaScript engine. **The macOS app is a developer preview for reading trusted HTTPS pages.** Sign in with test accounts only and avoid sensitive content. See [LICENSE](LICENSE) and [third-party notices](THIRD_PARTY.md).

[SmileyTech](https://smileytech.mk/) · [YouTube](https://www.youtube.com/@SmileyTech_MK) · [Instagram](https://www.instagram.com/smileytech.mk) · [Facebook](https://www.facebook.com/SmileyTechMK/) · [Medium](https://medium.com/@smileytech.mk) · [LinkedIn](https://www.linkedin.com/in/ngorgiev/) · [Buy Me a Coffee](https://buymeacoffee.com/smileytech.mk)

## Webly on macOS

![Webly on macOS in dark appearance, showing the address bar, side rail, search field and six Explore topics](docs/screenshots/macos.png)

*The native Mac preview running on Apple Silicon.*

## Try the macOS app

On a Mac with Apple command line tools and stable Rust installed, run

```sh
bash apps/macos/build.sh
open dist/Webly.app
```

1. Choose **Explore → Space** or type a topic into the large search field. Choose **Pictures** to search Wikimedia Commons or **Web** to use web search.
2. Press **⌘L**, search for `solar system` and open a DuckDuckGo result. Drag over text, press **⌘C** and use Back to return to the results.
3. Press **⌘D** to pin the page. Open a new tab with **⌘T** and choose **Pinned**. Use the side rail to open the complete list or view this session’s history.
4. For an offline test, choose **Go → Engine Demo** and click **Change color**. Webly runs the bundled JavaScript and repaints the card.

## Feature support

The **macOS preview** column describes what you can use in the app today. A **Partial** feature works within the stated limits. **Off** means this host disables the feature. **No** means the app lacks the feature. **Untested** indicates a configuration without a verified result. The last column distinguishes application behavior from capabilities available to other hosts. This is a feature inventory, not a standards conformance report.

### Platforms and browser controls

| Feature | macOS preview | Behavior and limits |
| --- | --- | --- |
| Native app | Yes | Apple AppKit supplies the controls. Webly renders page content. Tested on Apple Silicon. The build targets macOS 13 or later. |
| Intel Mac and universal binaries | Untested | The build produces a local architecture app. It does not assemble a universal binary. |
| Embedded builds | Separate host | The same Rust libraries can be embedded directly with a different SDK. The host supplies its own UI, network, storage and scheduling. |
| Windows and Linux | No | No native desktop application or installer for either platform yet. |
| Windows and tabs | Yes | ⌘N opens a window, ⌘T opens a tab, ⌘W closes it. Every page gets its own renderer process. |
| Address bar and search | Yes | ⌘L focuses the address. Bare domains use HTTPS. Plain search terms go to DuckDuckGo with strict Safe Search requested. |
| DuckDuckGo results | Partial | Edit the query above the results and press Return. Webly opens supported HTTPS result links directly. The HTML results page has no pagination or region controls here. Verification challenges can interrupt search. |
| Back, forward, reload and home | Yes | `⌘[` and `⌘]` move through the current tab. ⌘R reloads. The home button opens `webly://home/`. |
| Start page | Yes | The native search field, four suggested searches and six Explore topics adapt to window width. Recent, Most visited and Pinned show up to eight unique entries each. |
| Side rail | Yes | Home, Web, Wikipedia, Pictures, Pinned, History and a Finder shortcut to Downloads. Web opens the DuckDuckGo search field. |
| Wikipedia | Partial | Up to ten English Wikipedia results per search. The renderer starts at the article heading when available. Scroll up to see the contents list. No dedicated article reader or offline index. |
| Pictures | Partial | Up to nine Wikimedia Commons file results. Select a loaded preview to open its source or save the preview as PNG. Some formats have no preview. Check the source for author and reuse terms. |
| Ask AI | No | No model or AI service is connected. |
| History and session restore | Partial | Each tab has up to 256 back and forward entries. Webly restores the previous vertical offset where possible. The session list keeps up to 256 visits across tabs. Clear list resets Recent and Most visited. Back and forward entries remain until the tab closes. No session restore. |
| Pins and bookmarks | Partial | ⌘D toggles the current address. The list button and Pinned view show locally saved URLs, including pinned searches. No folders, import, export or sync. |
| Links and anchors | Partial | Click to follow a link. ⌘-click a text link for a new tab or right-click to copy its address. Section links support percent-encoded element IDs. No automatic pop-ups. |
| Scrolling and resize | Partial | Wheel, trackpad, arrow keys, Page Up, Page Down and Space scroll vertically. Resizing reflows the page. No nested scroll routing or horizontal panning. |
| Find in page | Partial | ⌘F searches, ⌘G advances. Up to 999 case-insensitive matches. Text split across drawing runs can be missed. |
| Text selection, copy and paste | Partial | Drag in rendered page text, double-click a word, triple-click a line or press ⌘A. Copy with ⌘C or the context menu. Plain text up to 8 MiB. Fixed or transformed text, bidirectional layouts and complex glyphs have selection limits. Paste works in native and page text fields. |
| Form controls | Partial | Text and password fields, text areas, checkboxes, radio buttons and single-choice lists work. Forms are sent by GET or POST over HTTPS. `required` and `maxlength` are checked, other validation is left to the site. A POST is never repeated by Reload, Back or crash recovery. A form is not passed on to another site. File uploads, date pickers, sliders and buttons that need scripts are unavailable. |
| Reader mode | No | The shared reader layout is available to embedders. The Mac app has no reader switch. |
| Page zoom, print and PDF | No | No zoom commands, print dialog or PDF viewer. |
| Saving and downloads | Partial | Save Preview writes a PNG of the displayed picture through a save dialog. No original file downloads, download manager or Save Page command. |
| Accessibility and input methods | Partial | Native controls use AppKit. Page fields accept keyboard layouts, dead keys, input methods, cut, copy and paste. Tab moves between text fields only. There is no undo in page fields. The page is a raster surface without a full accessibility tree. |
| Extensions and developer tools | No | No extension API, inspector or interactive script console. Developer examples run from the command line. |

### HTML, layout and graphics

| Feature | macOS preview | Behavior and limits |
| --- | --- | --- |
| HTML parsing and entities | Partial | Includes implied elements, common auto-closing rules, tables and named references. Nesting is capped at 512. Recovery for misnested formatting tags is simplified. |
| Character encodings | Partial | Pages and style sheets use their byte order mark or meta charset, else UTF-8, else windows-1252. The app does not pass on a charset given only in the HTTP header. |
| CSS cascade and selectors | Partial | Inline styles, style blocks, specificity, inheritance and common selectors. Unsupported rules or properties can change a page’s appearance. |
| Linked CSS | Partial | Loads up to 16 HTTPS sheets with `rel="stylesheet"` and CSS MIME type, including from CDNs. Nested imports are unavailable. |
| Responsive styles | Partial | Viewport media queries and some container queries. The preview uses light mode for page layout. |
| Blocks, inline text, lists and tables | Partial | Common flow and table layouts work. Complex pages can wrap or size differently. |
| Flexbox, grid and columns | Partial | Includes flex wrapping, gaps, grid tracks and spans. Multi-column balancing breaks between blocks. Advanced placement can differ. |
| Layers and effects | Partial | Software rasterization supports clipping, rounded corners, gradients, shadows and selected filters and transforms. No GPU compositor. |
| Animation and transitions | No | The engine has keyframe and transition logic. The Mac host does not drive a continuous animation timeline. |
| Fonts | Partial | The software port uses installed TrueType fonts. Set `WEBLY_FONT` to override discovery. No downloaded web fonts in the app. The separate font crate handles WOFF and WOFF2. |
| Pictures | Partial | ImageIO decodes one frame of a JPEG, PNG, GIF, WebP, BMP or ICO file. HEIC, AVIF and TIFF are not shown. On load, the host requests the same picture, srcset or lazy image candidate chosen by layout at 1× density. Resize can require a reload. Animated playback is unavailable. |
| Background images and SVG | Partial | AppKit draws up to 12 small static inline SVGs in the initial viewport after styling. Only basic shapes and paths are supported. External references, scripts, complex SVGs and CSS-only image downloads are unsupported. |
| Frames and embeds | No | Static embedded content shows a placeholder where space permits. Webly does not load embedded maps or third-party players. |
| Canvas 2D, WebGL and WebGPU | No | The script layer has a no-op 2D compatibility context. A visible canvas shows a Coming soon card where space permits. Background and tiny elements can be silent. |
| Audio, video and streaming | No | No in-page playback, capture, conferencing or protected media. Visible players can show a Coming soon card and fallback links. |

### JavaScript and web APIs

| Feature | macOS preview | Behavior and limits |
| --- | --- | --- |
| Bundled JavaScript | Yes | Go → Engine Demo uses the Rust bytecode VM, DOM mutation, event listeners and click dispatch. |
| Remote JavaScript | Off | Inline and external code from downloaded pages is never passed to the script loader. Webly shows usable static alternatives and a Coming soon message for script-only pages it recognizes. Interactive content can still be missing. |
| Language features | Partial | The VM implements classes, promises, async functions, generators, collections, typed arrays, BigInt and regular expressions. The test suite covers a subset of JavaScript. |
| DOM events, styles and observers | Partial | The core exposes DOM bindings, events and selected observers. Only trusted bundled content runs scripts in this preview. |
| Timers and animation frames | Partial | API bindings exist. The app does not continuously tick a script event loop. |
| ES modules and dedicated workers | Off | Module resolution, import maps, worker realms and messaging require a host loader and scheduler. A tab renderer process is distinct from a Web Worker. |
| Fetch and XMLHttpRequest | Off | The engine can issue requests through a host. This app only loads documents and selected page resources. |
| WebSocket and EventSource | No | Compatibility objects report connection failure. No live page sockets or server-sent events. |
| Web Storage | Off | The script runtime models local and session storage. No persistent page storage in this host. |
| IndexedDB, Cache API and service workers | No | IndexedDB is unavailable, the cache shim stays empty and there is no offline web app installation. |
| Web Crypto | Partial | The core implements selected hashes, HMAC, key derivation and AES modes. No RSA, ECDSA or ECDH. A host must supply secure randomness. The demo fallback is for tests only. |
| WebAssembly | No | No in-page WebAssembly runtime in the preview. |
| Geolocation, camera, microphone and notifications | No | No browser permission UI or device access for pages. |

### Networking, privacy and limits

| Feature | macOS preview | Behavior and limits |
| --- | --- | --- |
| HTTPS and redirects | Yes | URLSession handles TLS. Top-level HTTPS redirects are allowed. URLs containing user credentials are rejected. |
| HTTP, local files and other schemes | No | The app accepts HTTPS and internal Webly addresses for Home, About, Web, Wikipedia, Pictures, Pinned and History. No local file browsing. |
| Document types | Partial | Requires a successful 2xx HTML or XHTML response. XHTML goes through the HTML parser. Unsupported file types including PDF, audio and video show a Coming soon page. HTTP error bodies are not displayed. |
| Third-party resources | Restricted | Style sheets and images may come from other HTTPS hosts. Those hosts see your IP address and the request, but no cookies or referring page unless they are the host of the page, which gets its cookies. Redirects must stay on the same host. Known trackers, tiny pictures from other sites and local network addresses are not requested. A public name that resolves to a local address is not detected. The native search tools make separate requests. |
| Cookies | Partial | Kept by the app in memory, shared by the tabs and gone when you quit. **Webly → Clear Cookies and Sign Out** removes them earlier. Pages and renderers never see them. A site gets its cookies with its pages, and with style sheets and pictures from the same host. Other sites’ links and forms follow `SameSite`, and a cookie without it is not sent with another site’s form. |
| Signing in | Partial | Plain HTML sign-in forms work. A password is only sent by POST over HTTPS and only to the site of the page. It is shown as dots, cannot be copied and is not saved. macOS keeps the keys from other programs while you type it. Sign-in pages that need scripts, passkeys, HTTP authentication and a password manager are not available. Use test accounts only: there has been no independent security review. |
| Search privacy | Partial | Sending a query contacts the selected provider. Wikipedia and Pictures use the English Wikipedia and Wikimedia Commons APIs. Pictures requests previews from thumb.wikimedia.org or upload.wikimedia.org. Typing alone sends no suggestions. |
| Tracking prevention | Partial | A list of about 90 tracking and advertising services filters resource URLs. No comprehensive content blocker or private browsing mode. Searches leave the device and bookmarks persist. |
| Offline use and caching | Partial | Built-in pages and the standalone example work offline. A 64 MB memory cache, shared by open tabs and cleared on quit, follows the server’s caching rules. Back and forward reuse it, Reload does not. Nothing is cached on disk. No offline site archive or synchronization. |
| Resource limits | Enforced | Up to 8 MiB per document, 16 style sheets, 64 pictures and 2 MiB per resource response. Pictures decode to at most 1,024 pixels on the longest side. |
| Page resource budget | Enforced | CSS loads first, then pictures, with up to six downloads at once. The host skips CSS that would exceed 4 MiB and stops adding pictures above 64 MiB combined CSS and decoded image bytes. |
| Viewport and pixel density | Partial | Width and height each cap at 4,096 points. Text, shapes and controls are drawn at the display’s own density, up to 3×. A frame over 128 MB falls back to 1×. Pictures are still chosen at 1× density. |
| Timeouts | Enforced | Network request and resource timeouts are 14 and 24 seconds. The host stops a renderer that takes over 15 seconds to answer a command. |
| Sandbox | Partial | On macOS every page gets a new renderer, which gives up file, network, program and system service access before it reads a page. It keeps its pipes to the app and one system font. The app keeps the history of a tab and never sends it to a renderer. A typed address goes only to the renderer of the page it opens. The app also checks the addresses a renderer asks for. Downloaded pictures and inline icons are decoded in another process for each page, which has no access at all beyond its pipes. Limits: the app itself is not sandboxed, and macOS system calls are not filtered further. Other hosts that run the worker have to confine it themselves. |
| Isolation and distribution | Preview only | A stopped tab reloads once with its history and position. If the page stops again within a minute, Webly shows a message instead. The sandbox has had no independent security review. Local builds are ad hoc signed and unnotarized. |

## Standalone example and checks

Use stable Rust with a local TrueType font. The offline example clicks a button, checks the DOM and navigation, and saves `mini.png`.

```sh
cargo run --locked -p webly-browser --example mini
cargo test --locked --workspace --all-features
cargo build --locked --release -p smiley-js --example run
bash crates/js/tests/run.sh
cargo build --locked --release -p webly-worker
cargo test --locked -p webly-worker
python3 tools/test_worker.py
python3 tools/test_pages.py
bash apps/macos/build.sh
python3 tools/test_pictures.py
python3 tools/fuzz_worker.py
```

`test_pages.py` compares 30 original pages with approved pictures and needs a Mac’s Arial font. The fuzz check loads repeatable malformed documents and fails if the renderer crashes or hangs. It also types at random into forms. On macOS, the `webly-worker` tests try to break out of the renderer sandbox, and `test_worker.py` asks macOS what the running renderer may do. `test_pictures.py` does the same for the picture decoder of a built app and sends it damaged pictures. [CI](.github/workflows/ci.yml) runs these checks and builds the Mac app. The comparison suite uses Python 3 and Node. Use trusted local inputs only. On macOS, after building the app, run the offline smoke test below. The smoke test uses in-memory pins and a private pasteboard for selection and copy checks. Append `--network-test` to check DuckDuckGo searches for “solar system” and “example domain”, article navigation, Back, resizing, example.org, Wikipedia and Commons previews. The live checks depend on external results and page layouts. They do not save files.

`python3 tools/test_app.py` builds a separate test app and drives it against an HTTPS server on your own Mac. It checks loading, caching and page behavior from download to painted pixels. Only that build in `target/local-test` accepts the test server’s certificate.

```sh
dist/Webly.app/Contents/MacOS/Webly --smoke-test
```

## Embedding and maintenance

Choose the SDK in your application independently of the compilation target. The shared libraries use `no_std` and `alloc`. Install one [paint provider](crates/paint/src/lib.rs) before layout or painting. A native host can use the Rust libraries directly without the worker or desktop SDK. The [software port](crates/software/src/lib.rs) is an alternative for hosts with a filesystem. Layout, hit testing and scrolling always use CSS pixels. Call `Page::set_scale` to paint for a denser display.

When adding a capability, update the appropriate row and its test. Check the [page controller](crates/browser/src/page.rs), [worker protocol](crates/worker/src/main.rs), [script bindings](crates/web/src/script/prelude.js), [Mac controls](apps/macos/main.swift) and [network policy](apps/macos/Network.swift) before marking a feature available in the app.
