# Third-party material

Retain this file and the notices in the source.

* crates/web/src/html/entities.rs is generated from the [WHATWG named character references](https://html.spec.whatwg.org/entities.json). All 2,231 keys and character values, including legacy semicolon omissions, matched the 13 December 2026 retrieval (SHA-256 d741d877ac77c4194c4ad526b5b4a19aef8dfe411ab840a466891cdbb9f362e6). For source incorporation see the [HTML license](https://github.com/whatwg/html/blob/main/LICENSE) and notices/WHATWG.txt.
* crates/js/tests/js/nacl.js includes nacl-fast.js 1.0.3 from [TweetNaCl.js](https://github.com/dchest/tweetnacl-js), ported by Dmitry Chestnykh and Devi Mandiri, derived from TweetNaCl 20140427. The embedded file matches npm tweetnacl 1.0.3 nacl-fast.js (SHA-256 6bcd37a3b20dce913f82d4b23e4e2b661058b4b953df8a3f8c45d56ac4f72447). See notices/TweetNaCl.txt. Its public domain statement, attribution and test additions are preserved in that file.
* The macOS app icon and start-page artwork are exports from the SmileyOS SDK tile and glyph renderer. SparkLens is original SDK artwork. Topic symbols include Lucide designs. Keep [the SDK MIT license](notices/Artwork-MIT.txt) and [Lucide and Feather notices](notices/Lucide.txt) with these files.
* Cargo.lock records source packages and checksums. Tools and examples have additional dependencies. See notices/dependencies.txt for the Mac development workspace. Regenerate with python3 tools/notices.py after fetching the locked packages. The software port reads installed fonts locally. No system fonts are distributed here.

Release review is incomplete. Before distribution verify the source ledger, generated data, test fixtures and complete notices for every binary and dependency. Keep existing copyright and license notices with any redistribution.
