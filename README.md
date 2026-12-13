# Webly

Webly is an embeddable Rust browser with its own HTML parser, CSS cascade, layout, rendering, DOM and JavaScript engine. Private development preview. See LICENSE and THIRD_PARTY.md.

## Try the offline example

Use stable Rust with a local TrueType font. Set WEBLY_FONT to a font file if system font discovery fails.

    cargo run --locked -p webly-browser --example mini

The example runs the bundled start page, clicks a button, checks a DOM update and navigation, and saves mini.png.

## Embedding

Choose the host SDK in your application independently of the compilation target. The shared crates use no_std and alloc. Install one webly-paint table at startup. The table supplies fonts and graphics primitives. Use a port such as webly-software for a desktop process. Supply network responses, storage and native controls through the host. Each webly-worker process owns one tab, exchanges framed messages on its pipes and uses the same Page implementation as the example. Process separation is not a security sandbox. Use trusted test content only.

## Checks

    cargo test --locked --workspace --all-features
    cargo build --locked -p smiley-js --release --example run
    bash crates/js/tests/run.sh

The last command uses Python 3 and Node. File-based developer tools and JS tests are for trusted local inputs only.

## macOS preview

On a Mac with the Apple command line tools and Rust installed, run

    bash apps/macos/build.sh
    dist/Webly.app/Contents/MacOS/Webly --smoke-test
    open dist/Webly.app

The build is local and ad hoc signed. It uses AppKit for native windows, tabs, menus and bookmarks, URLSession for HTTPS and ImageIO for pictures. Webly draws the page. Command-L opens the address bar, Command-T opens another tab, Command-D toggles a bookmark and Command-F searches the page. Plain search terms go to DuckDuckGo. Bookmarks persist locally. History lasts for the current tab.

This is a reading preview for trusted pages. Remote scripts, cookies, remote form submission and cross-origin subresources are disabled. The bundled start page runs a local script. The preview does not support logins, extensions, general downloads, audio or video. Avoid sensitive content. Pages can still crash or stall the renderer.

The OS host can use the libraries directly without the worker, software font port or desktop application. Its native UI, services and scheduling belong in the embedding repository.
