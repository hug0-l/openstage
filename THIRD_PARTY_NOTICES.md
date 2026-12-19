# Third-party notices

OpenStage (`openstage-core`) is licensed under the Apache License 2.0 (see `LICENSE`).
This file lists every third-party crate pinned in `Cargo.lock`, including runtime,
build-time, target-specific and dev-only (test) dependencies, with the exact version, the
license declared by the crate, how OpenStage uses it, and where its full license text is
reproduced.

## Policy

- Only permissive third-party licenses are used: MIT, Apache-2.0, ISC, BSD-3-Clause,
  Unlicense, CDLA-Permissive-2.0, Unicode-3.0 and Apache-2.0 WITH LLVM-exception. No
  copyleft (GPL/AGPL/LGPL/MPL) dependency is present.
- Full license texts are copied verbatim from each published crate package into
  `licenses/<crate>-<version>/` (the directory name is linked in the table below).
  For `ring`, the additional `LICENSE-BoringSSL`, `LICENSE-other-bits` and bundled
  `once_cell` license texts referenced by its `LICENSE` file are included as well.
- `asn1-rs-impl 0.2.0` declares `MIT/Apache-2.0` in its `Cargo.toml` but ships no license
  file; the canonical MIT and Apache-2.0 texts are reproduced in its directory with a
  `NOTE.txt` explaining this.
- Scope legend: **runtime** = reachable from `[dependencies]` through normal, build or
  target-specific edges; **dev-only** = reachable only through `[dev-dependencies]`
  (`rcgen`, used to generate loopback certificates for TLS tests).

## Direct dependencies

- Runtime: `serde_json`, `ureq`, `rustls`, `webpki-root-certs`
- Dev-only: `rcgen`

## Crates in `Cargo.lock` (77 third-party packages)

| Crate | Version | License (declared) | Scope | Usage | Full license texts |
| --- | --- | --- | --- | --- | --- |
| `asn1-rs` | 0.7.2 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (der-parser, oid-registry, x509-parser) | [`licenses/asn1-rs-0.7.2/`](licenses/asn1-rs-0.7.2/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `asn1-rs-derive` | 0.6.0 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs) | [`licenses/asn1-rs-derive-0.6.0/`](licenses/asn1-rs-derive-0.6.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `asn1-rs-impl` | 0.2.0 | MIT/Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs) | [`licenses/asn1-rs-impl-0.2.0/`](licenses/asn1-rs-impl-0.2.0/) (`LICENSE-APACHE`, `LICENSE-MIT`, `NOTE.txt`) |
| `autocfg` | 1.5.2 | Apache-2.0 OR MIT | dev-only | dev-only: transitive dependency of test certificate generator (num-traits) | [`licenses/autocfg-1.5.2/`](licenses/autocfg-1.5.2/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `base64` | 0.23.1 | MIT OR Apache-2.0 | runtime | ureq / ureq-proto HTTP encoding support | [`licenses/base64-0.23.1/`](licenses/base64-0.23.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `bit-vec` | 0.9.1 | Apache-2.0 OR MIT | dev-only | dev-only: transitive dependency of test certificate generator (yasna) | [`licenses/bit-vec-0.9.1/`](licenses/bit-vec-0.9.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `bytes` | 1.12.2 | MIT | runtime | byte buffers used by ureq-proto and http | [`licenses/bytes-1.12.2/`](licenses/bytes-1.12.2/) (`LICENSE`) |
| `cc` | 1.15.0 | MIT OR Apache-2.0 | runtime | build-time: compiles ring C/assembly sources | [`licenses/cc-1.15.0/`](licenses/cc-1.15.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 | runtime | platform cfg helper used by ring and rustls | [`licenses/cfg-if-1.0.5/`](licenses/cfg-if-1.0.5/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `data-encoding` | 2.11.1 | MIT | dev-only | dev-only: transitive dependency of test certificate generator (x509-parser) | [`licenses/data-encoding-2.11.1/`](licenses/data-encoding-2.11.1/) (`LICENSE`) |
| `der-parser` | 10.0.0 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (x509-parser) | [`licenses/der-parser-10.0.0/`](licenses/der-parser-10.0.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `deranged` | 0.5.9 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (time) | [`licenses/deranged-0.5.9/`](licenses/deranged-0.5.9/) (`LICENSE-Apache`, `LICENSE-MIT`) |
| `displaydoc` | 0.2.7 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs, der-parser) | [`licenses/displaydoc-0.2.7/`](licenses/displaydoc-0.2.7/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `find-msvc-tools` | 0.1.18 | MIT OR Apache-2.0 | runtime | build-time: cc helper for locating MSVC tools (ring build) | [`licenses/find-msvc-tools-0.1.18/`](licenses/find-msvc-tools-0.1.18/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `getrandom` | 0.2.17 | MIT OR Apache-2.0 | runtime | operating-system random source for ring | [`licenses/getrandom-0.2.17/`](licenses/getrandom-0.2.17/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `http` | 1.6.0 | MIT OR Apache-2.0 | runtime | HTTP request/response types used by ureq | [`licenses/http-1.6.0/`](licenses/http-1.6.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `httparse` | 1.10.1 | MIT OR Apache-2.0 | runtime | HTTP/1.x header parsing in ureq-proto | [`licenses/httparse-1.10.1/`](licenses/httparse-1.10.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | runtime | integer formatting in serde_json | [`licenses/itoa-1.0.19/`](licenses/itoa-1.0.19/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `lazy_static` | 1.5.1 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (x509-parser) | [`licenses/lazy_static-1.5.1/`](licenses/lazy_static-1.5.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | runtime | platform bindings for ring | [`licenses/libc-0.2.191/`](licenses/libc-0.2.191/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `log` | 0.4.35 | MIT OR Apache-2.0 | runtime | logging facade used by ureq and rustls | [`licenses/log-0.4.35/`](licenses/log-0.4.35/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `memchr` | 2.8.4 | Unlicense OR MIT | runtime | byte search used by serde_json | [`licenses/memchr-2.8.4/`](licenses/memchr-2.8.4/) (`COPYING`, `LICENSE-MIT`, `UNLICENSE`) |
| `minimal-lexical` | 0.2.1 | MIT/Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (nom) | [`licenses/minimal-lexical-0.2.1/`](licenses/minimal-lexical-0.2.1/) (`LICENSE-APACHE`, `LICENSE-MIT`, `LICENSE.md`) |
| `nom` | 7.1.3 | MIT | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs, der-parser, rusticata-macros, x509-parser) | [`licenses/nom-7.1.3/`](licenses/nom-7.1.3/) (`LICENSE`) |
| `num-bigint` | 0.4.8 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (der-parser) | [`licenses/num-bigint-0.4.8/`](licenses/num-bigint-0.4.8/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `num-conv` | 0.2.2 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (time, time-macros) | [`licenses/num-conv-0.2.2/`](licenses/num-conv-0.2.2/) (`LICENSE-Apache`, `LICENSE-MIT`) |
| `num-integer` | 0.1.47 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (num-bigint) | [`licenses/num-integer-0.1.47/`](licenses/num-integer-0.1.47/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs, der-parser, num-bigint, num-integer) | [`licenses/num-traits-0.2.19/`](licenses/num-traits-0.2.19/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `oid-registry` | 0.8.1 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (x509-parser) | [`licenses/oid-registry-0.8.1/`](licenses/oid-registry-0.8.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `once_cell` | 1.21.4 | MIT OR Apache-2.0 | runtime | lazy initialization in rustls | [`licenses/once_cell-1.21.4/`](licenses/once_cell-1.21.4/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `pem` | 4.0.1 | MIT | dev-only | dev-only: transitive dependency of test certificate generator (rcgen) | [`licenses/pem-4.0.1/`](licenses/pem-4.0.1/) (`LICENSE.md`) |
| `percent-encoding` | 2.3.2 | MIT OR Apache-2.0 | runtime | URI percent-encoding in ureq | [`licenses/percent-encoding-2.3.2/`](licenses/percent-encoding-2.3.2/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `powerfmt` | 0.2.1 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (time) | [`licenses/powerfmt-0.2.1/`](licenses/powerfmt-0.2.1/) (`LICENSE-Apache`, `LICENSE-MIT`) |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | runtime | proc-macro support for serde_derive | [`licenses/proc-macro2-1.0.107/`](licenses/proc-macro2-1.0.107/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | runtime | proc-macro code generation for serde_derive | [`licenses/quote-1.0.47/`](licenses/quote-1.0.47/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `rcgen` | 0.14.12 | MIT OR Apache-2.0 | dev-only | dev-only: generates loopback CA and server certificates for the TLS tests | [`licenses/rcgen-0.14.12/`](licenses/rcgen-0.14.12/) (`LICENSE`) |
| `ring` | 0.17.14 | Apache-2.0 AND ISC | runtime | cryptographic primitives and TLS key exchange/signing for rustls | [`licenses/ring-0.17.14/`](licenses/ring-0.17.14/) (`LICENSE`, `LICENSE-BoringSSL`, `LICENSE-other-bits`, `once_cell-LICENSE-APACHE`, `once_cell-LICENSE-MIT`) |
| `rusticata-macros` | 4.1.0 | MIT/Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs, der-parser, x509-parser) | [`licenses/rusticata-macros-4.1.0/`](licenses/rusticata-macros-4.1.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `rustls` | 0.23.49 | Apache-2.0 OR ISC OR MIT | runtime | TLS implementation: certificate-chain and hostname verification (ring crypto provider) | [`licenses/rustls-0.23.49/`](licenses/rustls-0.23.49/) (`LICENSE-APACHE`, `LICENSE-ISC`, `LICENSE-MIT`) |
| `rustls-pki-types` | 1.16.0 | MIT OR Apache-2.0 | runtime | certificate and key types for rustls | [`licenses/rustls-pki-types-1.16.0/`](licenses/rustls-pki-types-1.16.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `rustls-webpki` | 0.103.17 | ISC | runtime | certificate path and hostname validation for rustls | [`licenses/rustls-webpki-0.103.17/`](licenses/rustls-webpki-0.103.17/) (`LICENSE`) |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | runtime | serialization traits used by serde_json | [`licenses/serde-1.0.230/`](licenses/serde-1.0.230/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | runtime | core serialization traits used by serde_json | [`licenses/serde_core-1.0.230/`](licenses/serde_core-1.0.230/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | runtime | derive macros for serde (serde_json support) | [`licenses/serde_derive-1.0.230/`](licenses/serde_derive-1.0.230/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | runtime | JSON serialization/deserialization for API routes, state persistence and payloads | [`licenses/serde_json-1.0.157/`](licenses/serde_json-1.0.157/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `shlex` | 2.0.1 | MIT OR Apache-2.0 | runtime | build-time: shell-style argument quoting in cc (ring build) | [`licenses/shlex-2.0.1/`](licenses/shlex-2.0.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `subtle` | 2.6.1 | BSD-3-Clause | runtime | constant-time operations used by rustls-webpki | [`licenses/subtle-2.6.1/`](licenses/subtle-2.6.1/) (`LICENSE`) |
| `syn` | 2.0.119 | MIT OR Apache-2.0 | dev-only | dev-only: proc-macro parsing used by ASN.1/X.509 derive macros in the test certificate generator | [`licenses/syn-2.0.119/`](licenses/syn-2.0.119/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | runtime | proc-macro parsing for serde_derive | [`licenses/syn-3.0.10/`](licenses/syn-3.0.10/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `synstructure` | 0.13.2 | MIT | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs-derive) | [`licenses/synstructure-0.13.2/`](licenses/synstructure-0.13.2/) (`LICENSE`) |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs, x509-parser) | [`licenses/thiserror-2.0.21/`](licenses/thiserror-2.0.21/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `thiserror-impl` | 2.0.21 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (thiserror) | [`licenses/thiserror-impl-2.0.21/`](licenses/thiserror-impl-2.0.21/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `time` | 0.3.55 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (asn1-rs, rcgen, x509-parser, yasna) | [`licenses/time-0.3.55/`](licenses/time-0.3.55/) (`LICENSE-Apache`, `LICENSE-MIT`) |
| `time-core` | 0.1.9 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (time, time-macros) | [`licenses/time-core-0.1.9/`](licenses/time-core-0.1.9/) (`LICENSE-Apache`, `LICENSE-MIT`) |
| `time-macros` | 0.2.32 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (time) | [`licenses/time-macros-0.2.32/`](licenses/time-macros-0.2.32/) (`LICENSE-Apache`, `LICENSE-MIT`) |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | runtime | identifier validation for proc-macro2/syn | [`licenses/unicode-ident-1.0.27/`](licenses/unicode-ident-1.0.27/) (`LICENSE-APACHE`, `LICENSE-MIT`, `LICENSE-UNICODE`) |
| `untrusted` | 0.9.0 | ISC | runtime | safe parsing primitives used by ring and rustls-webpki | [`licenses/untrusted-0.9.0/`](licenses/untrusted-0.9.0/) (`LICENSE.txt`) |
| `ureq` | 3.6.0 | MIT OR Apache-2.0 | runtime | outbound HTTP(S) client for the multistream controller transport and webhook delivery | [`licenses/ureq-3.6.0/`](licenses/ureq-3.6.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `ureq-proto` | 0.7.2 | MIT OR Apache-2.0 | runtime | HTTP/1.1 protocol implementation used by ureq | [`licenses/ureq-proto-0.7.2/`](licenses/ureq-proto-0.7.2/) (`LICENSE-APACHE.txt`, `LICENSE-MIT.txt`) |
| `utf8-zero` | 0.8.1 | MIT OR Apache-2.0 | runtime | zero-copy UTF-8 helpers used by ureq-proto | [`licenses/utf8-zero-0.8.1/`](licenses/utf8-zero-0.8.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | runtime | target-specific getrandom support for wasm32-wasi (not compiled on desktop targets) | [`licenses/wasi-0.11.1+wasi-snapshot-preview1/`](licenses/wasi-0.11.1+wasi-snapshot-preview1/) (`LICENSE-APACHE`, `LICENSE-Apache-2.0_WITH_LLVM-exception`, `LICENSE-MIT`) |
| `webpki-root-certs` | 1.0.12 | CDLA-Permissive-2.0 | runtime | Mozilla root CA certificates (DER), trusted alongside an extra CA PEM from OCSTAGE_TLS_CA_FILE | [`licenses/webpki-root-certs-1.0.12/`](licenses/webpki-root-certs-1.0.12/) (`LICENSE`) |
| `webpki-roots` | 1.0.12 | CDLA-Permissive-2.0 | runtime | Mozilla root CA trust anchors for ureq/rustls (RootCerts::WebPki) | [`licenses/webpki-roots-1.0.12/`](licenses/webpki-roots-1.0.12/) (`LICENSE`) |
| `windows-sys` | 0.52.0 | MIT OR Apache-2.0 | runtime | target-specific Windows API bindings for ring/getrandom | [`licenses/windows-sys-0.52.0/`](licenses/windows-sys-0.52.0/) (`license-apache-2.0`, `license-mit`) |
| `windows-targets` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows-targets-0.52.6/`](licenses/windows-targets-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_aarch64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_aarch64_gnullvm-0.52.6/`](licenses/windows_aarch64_gnullvm-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_aarch64_msvc` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_aarch64_msvc-0.52.6/`](licenses/windows_aarch64_msvc-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_i686_gnu` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_i686_gnu-0.52.6/`](licenses/windows_i686_gnu-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_i686_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_i686_gnullvm-0.52.6/`](licenses/windows_i686_gnullvm-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_i686_msvc` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_i686_msvc-0.52.6/`](licenses/windows_i686_msvc-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_x86_64_gnu` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_x86_64_gnu-0.52.6/`](licenses/windows_x86_64_gnu-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_x86_64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_x86_64_gnullvm-0.52.6/`](licenses/windows_x86_64_gnullvm-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `windows_x86_64_msvc` | 0.52.6 | MIT OR Apache-2.0 | runtime | target-specific Windows import libraries for windows-sys | [`licenses/windows_x86_64_msvc-0.52.6/`](licenses/windows_x86_64_msvc-0.52.6/) (`license-apache-2.0`, `license-mit`) |
| `x509-parser` | 0.18.1 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (rcgen) | [`licenses/x509-parser-0.18.1/`](licenses/x509-parser-0.18.1/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `yasna` | 0.6.0 | MIT OR Apache-2.0 | dev-only | dev-only: transitive dependency of test certificate generator (rcgen) | [`licenses/yasna-0.6.0/`](licenses/yasna-0.6.0/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `zeroize` | 1.9.2 | Apache-2.0 OR MIT | runtime | secret zeroization used by rustls and ring | [`licenses/zeroize-1.9.2/`](licenses/zeroize-1.9.2/) (`LICENSE-APACHE`, `LICENSE-MIT`) |
| `zmij` | 1.0.23 | MIT | runtime | float formatting used by serde_json | [`licenses/zmij-1.0.23/`](licenses/zmij-1.0.23/) (`LICENSE-MIT`) |

## Verification

- The table is generated from `cargo metadata` for the committed `Cargo.lock`; the package
  count matches `Cargo.lock` minus `openstage-core` itself.
- Every row points at a `licenses/<crate>-<version>/` directory containing the license
  file(s) shipped with that crate.
