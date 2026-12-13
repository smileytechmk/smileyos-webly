# Webly

Webly is an embeddable Rust browser with its own HTML parser, CSS cascade, layout, renderer, DOM and JavaScript engine. **The macOS app is a developer preview for reading trusted HTTPS pages.** Avoid credentials and sensitive content. See [LICENSE](LICENSE) and [third-party notices](THIRD_PARTY.md).

## Try the macOS app

On a Mac with Apple command line tools and stable Rust installed, run

```sh
bash apps/macos/build.sh
open dist/Webly.app
```

1. Choose **Explore → Space** or type a topic into the large search field. Choose **Pictures** to search Wikimedia Commons or **Web** to use web search.
2. Press **⌘L**, enter `example.org` and press Return. Check the title and try the Back button.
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
| Windows and tabs | Yes | ⌘N opens a window, ⌘T opens a tab, ⌘W closes it. Each tab has its own renderer process. |
| Address bar and search | Yes | ⌘L focuses the address. Bare domains use HTTPS. Plain search terms go to DuckDuckGo with strict Safe Search requested. |
| Back, forward, reload and home | Yes | `⌘[` and `⌘]` move through the current tab. ⌘R reloads. The home button opens `webly://home/`. |
| Start page | Yes | The native search field, four suggested searches and six Explore topics adapt to window width. Recent, Most visited and Pinned show up to eight unique entries each. |
| Side rail | Yes | Home, Web, Wikipedia, Pictures, Pinned, History and a Finder shortcut to Downloads. Web focuses the address field. |
| Wikipedia | Partial | Up to ten English Wikipedia results per search. Open an article in the normal renderer. No dedicated article reader or offline index. |
| Pictures | Partial | Up to nine Wikimedia Commons file results. Select a loaded preview to open its source or save the preview as PNG. Some formats have no preview. Check the source for author and reuse terms. |
| Ask AI | No | No model or AI service is connected. |
| History and session restore | Partial | Each tab has up to 256 back and forward entries. The session list keeps up to 256 visits across tabs. Clear list resets Recent and Most visited. Back and forward entries remain until the tab closes. No session restore. |
| Pins and bookmarks | Partial | ⌘D toggles the current address. The list button and Pinned view show locally saved URLs, including pinned searches. No folders, import, export or sync. |
| Links and anchors | Partial | Click links to navigate. Same-document fragments can target element IDs. No separate handling for pop-ups or links requesting a new tab. |
| Scrolling and resize | Partial | Wheel, trackpad, arrow keys, Page Up, Page Down and Space scroll vertically. Resizing reflows the page. No nested scroll routing or horizontal panning. |
| Find in page | Partial | ⌘F searches, ⌘G advances. Up to 999 case-insensitive matches. Text split across drawing runs can be missed. |
| Text selection, copy and paste | Partial | Native address and search field editing works. The rendered page has no general text selection or copy action. |
| Form controls | Partial | Checkboxes and radio buttons can toggle. The engine can construct GET and POST submissions. Page text input, uploads and submission are unavailable in this app. |
| Reader mode | No | The shared reader layout is available to embedders. The Mac app has no reader switch. |
| Page zoom, print and PDF | No | No zoom commands, print dialog or PDF viewer. |
| Saving and downloads | Partial | Save Preview writes a PNG of the displayed picture through a save dialog. No original file downloads, download manager or Save Page command. |
| Accessibility and input methods | Partial | Native controls use AppKit. The page is a raster surface without a full accessibility tree, keyboard focus traversal or text composition. |
| Extensions and developer tools | No | No extension API, inspector or interactive script console. Developer examples run from the command line. |

### HTML, layout and graphics

| Feature | macOS preview | Behavior and limits |
| --- | --- | --- |
| HTML parsing and entities | Partial | Includes implied elements, common auto-closing rules, tables and named references. Nesting is capped at 512. Recovery for misnested formatting tags is simplified. |
| Character encodings | Partial | The app decodes bodies as UTF-8 with replacement. The engine also offers a BOM, HTTP and meta charset decoder for hosts that wire it in. |
| CSS cascade and selectors | Partial | Inline styles, style blocks, specificity, inheritance and common selectors. Unsupported rules or properties can change a page’s appearance. |
| Linked CSS | Partial | Loads same-origin HTTPS links with `rel="stylesheet"` and CSS MIME type. Nested imports and CDN styles are unavailable. |
| Responsive styles | Partial | Viewport media queries and some container queries. The preview uses light mode for page layout. |
| Blocks, inline text, lists and tables | Partial | Common flow and table layouts work. Complex pages can wrap or size differently. |
| Flexbox, grid and columns | Partial | Includes flex wrapping, gaps, grid tracks and spans. Multi-column balancing breaks between blocks. Advanced placement can differ. |
| Layers and effects | Partial | Software rasterization supports clipping, rounded corners, gradients, shadows and selected filters and transforms. No GPU compositor. |
| Animation and transitions | No | The engine has keyframe and transition logic. The Mac host does not drive a continuous animation timeline. |
| Fonts | Partial | The software port uses installed TrueType fonts. Set `WEBLY_FONT` to override discovery. No downloaded web fonts in the app. The separate font crate handles WOFF and WOFF2. |
| Pictures | Partial | Same-origin `img src` images use ImageIO. Format support depends on the OS. One thumbnail frame is decoded. No animated playback or full responsive picture selection. |
| Background images and SVG | Partial | The engine can describe backgrounds and SVG content. The preview does not fetch CSS-only image URLs or provide a complete SVG renderer. |
| Frames and embeds | No | The core models frame documents. The preview does not load embedded browsing contexts, maps or third-party players. |
| Canvas 2D, WebGL and WebGPU | No | The script layer has a no-op 2D compatibility context. Drawing commands produce no canvas pixels. |
| Audio, video and streaming | No | No in-page playback, capture, conferencing or protected media. Some elements show placeholders. |

### JavaScript and web APIs

| Feature | macOS preview | Behavior and limits |
| --- | --- | --- |
| Bundled JavaScript | Yes | Go → Engine Demo uses the Rust bytecode VM, DOM mutation, event listeners and click dispatch. |
| Remote JavaScript | Off | Inline and external code from downloaded pages is never passed to the script loader. Client-rendered sites may appear blank. |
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
| HTTP, local files and other schemes | No | The app accepts HTTPS and internal Webly addresses for Home, About, Wikipedia, Pictures, Pinned and History. No local file browsing. |
| Document types | Partial | Requires a successful 2xx HTML or XHTML response. XHTML goes through the HTML parser. Other types and HTTP error bodies are not displayed. |
| Third-party resources | Off | Page stylesheets and images must share the document’s HTTPS host and effective port, including after redirects. The native search tools have separate requests described below. |
| Cookies, authentication and password manager | Off | Ephemeral requests use no cookie jar or credential store. Sign-in flows and saved passwords are unavailable. |
| Search privacy | Partial | Sending a query contacts the selected provider. Wikipedia and Pictures use the English Wikipedia and Wikimedia Commons APIs. Pictures requests previews from thumb.wikimedia.org or upload.wikimedia.org. Typing alone sends no suggestions. |
| Tracking prevention | Partial | A list filters selected resource URLs. No comprehensive content blocker or private browsing mode. Searches leave the device and bookmarks persist. |
| Offline use and caching | Partial | Built-in pages and the standalone example work offline. No URL cache, offline site archive or synchronization. |
| Resource limits | Enforced | Up to 8 MiB per document, 32 distinct resource candidates and 2 MiB per resource response. Pictures decode to at most 1,024 pixels on the longest side. |
| Page resource budget | Enforced | CSS loads first. The host stops adding CSS above 4 MiB and stops adding pictures above 24 MiB combined CSS and decoded image bytes. |
| Viewport and pixel density | Partial | Width and height each cap at 4,096 pixels. Drawing uses one raster pixel per view point, so Retina text can look soft. |
| Timeouts | Enforced | Network request and resource timeouts are 14 and 24 seconds. The host stops a renderer that takes over 15 seconds to answer a command. |
| Isolation and distribution | Preview only | Separate processes limit the impact of a crash. There is no production renderer sandbox or security sign-off. Local builds are ad hoc signed and unnotarized. |

## Standalone example and checks

Use stable Rust with a local TrueType font. The offline example clicks a button, checks the DOM and navigation, and saves `mini.png`.

```sh
cargo run --locked -p webly-browser --example mini
cargo test --locked --workspace --all-features
cargo build --locked --release -p smiley-js --example run
bash crates/js/tests/run.sh
cargo build --locked --release -p webly-worker
python3 tools/test_worker.py
```

The comparison suite uses Python 3 and Node. Use trusted local inputs only. On macOS, after building the app, run the offline smoke test below. The smoke test uses temporary in-memory pins. Append `--network-test` to visit example.org, search Wikipedia for Space and search Commons for volcanoes. It checks the preview sheet and PNG encoding without saving files.

```sh
dist/Webly.app/Contents/MacOS/Webly --smoke-test
```

## Embedding and maintenance

Choose the SDK in your application independently of the compilation target. The shared libraries use `no_std` and `alloc`. Install one [paint provider](crates/paint/src/lib.rs) before layout or painting. A native host can use the Rust libraries directly without the worker or desktop SDK. The [software port](crates/software/src/lib.rs) is an alternative for hosts with a filesystem.

When adding a capability, update the appropriate row and its test. Check the [page controller](crates/browser/src/page.rs), [worker protocol](crates/worker/src/main.rs), [script bindings](crates/web/src/script/prelude.js), [Mac controls](apps/macos/main.swift) and [network policy](apps/macos/Network.swift) before marking a feature available in the app.
