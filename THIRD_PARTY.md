# Third-party material

Retain this file and the notices in the source.

* crates/web/src/html/entities.rs is generated from the [WHATWG named character references](https://html.spec.whatwg.org/entities.json). The precise input revision and data grant still need verification before publication.
* crates/js/tests/js/nacl.js includes nacl-fast.js 1.0.3 from [TweetNaCl.js](https://github.com/dchest/tweetnacl-js), ported by Dmitry Chestnykh and Devi Mandiri, derived from TweetNaCl 20140427. Its public domain statement, attribution and test additions are preserved in that file.
* Cargo.lock records source packages and checksums. Tools and examples have additional dependencies. See the registry packages for their full terms. The software port reads installed fonts locally. No system fonts are distributed here.

Release review is incomplete. Before distribution verify the source ledger, generated data, test fixtures and complete notices for every binary and dependency. Keep existing copyright and license notices with any redistribution.
