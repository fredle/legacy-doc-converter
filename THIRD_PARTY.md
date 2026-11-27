# Third-party code

The app reads old formats with libraries from the Document Liberation
Project, compiled into the exe from the sources under `vendor/` (see
`build.rs`). Their licence files are kept beside the sources.

| Component | Version | Source | Licence | Licence files |
|---|---|---|---|---|
| librevenge | 0.0.5 | https://dev-www.libreoffice.org/src/librevenge-0.0.5.tar.bz2 | MPL 2.0 or LGPL 2.1+ | `vendor/librevenge/COPYING.MPL`, `COPYING.LGPL` |
| libwpd | 0.10.3 | https://dev-www.libreoffice.org/src/libwpd-0.10.3.tar.xz | MPL 2.0 or LGPL 2.1+ | `vendor/libwpd/COPYING.MPL`, `COPYING.LGPL` |
| libwps | 0.4.14 | https://dev-www.libreoffice.org/src/libwps-0.4.14.tar.xz | MPL 2.0 or LGPL 2.1+ | `vendor/libwps/COPYING.MPL`, `COPYING.LGPL` |
| Boost (headers only, the subset these libraries include) | 1.86.0 | https://archives.boost.io/release/1.86.0/source/ | Boost Software License 1.0 | `vendor/boost/LICENSE_1_0.txt` |
| zlib | 1.3.1 | https://zlib.net/fossils/zlib-1.3.1.tar.gz | zlib licence | `vendor/zlib/LICENSE` |

The app uses these libraries under the Mozilla Public License 2.0. Their
source files are unchanged; the only additions are our own bridge,
`native/bridge.cpp`. MPL 2.0 requires that the source of these files stays
available to anyone who receives the app: it is in this repository.

Only the Boost headers the three libraries actually include on the MSVC
compiler are vendored (found with `cl /showIncludes`), plus all of
`boost/config`.

## Rust crates

The Rust dependencies are listed in `Cargo.toml` / `Cargo.lock`; each is
under its own licence (mostly MIT or Apache 2.0).

## Test files

`tests/samples/` holds freely published test files:

- From the LibreOffice source tree (`writerperfect/qa/unit/data` and
  `sc/qa/unit/data`), MPL 2.0: `WP1.wpd`, `WP3.wpd`, `WP4.wp`, `WP5.wp`,
  `WP6.wpd`, `Works_*.wps`, `Works_*.wks`, `Works_*.wdb`, `Write_3.1.wri`,
  `Word_5.0_DOS.doc`, `Lotus*.wk1`/`.123`, `QuattroPro.*`,
  `universal-content.123`, `tdf148749.123`, `gnome647171-1.wks`, and the
  deliberately broken `CVE-*` files.
- From the Apache Tika test corpus, Apache License 2.0: `testWordPerfect*`,
  `testWORKS*`, `testLotus123*`, `testQUATTRO*`, `testQuattro*`.
