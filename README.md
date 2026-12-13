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
