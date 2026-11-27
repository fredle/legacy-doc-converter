# Legacy Document Converter - WPD, WPS, 123

Convert old WordPerfect, Works, Lotus 1-2-3 and Quattro Pro files to
formats that open today.

Boxes of floppies and old backups are full of files that nothing on a new
PC opens. Drop them on the window, read each one in the preview, choose
what they should become and press Convert. Nothing is uploaded.

## What it does

- Reads WordPerfect documents (1.x, 4.2, 5.x, 6 and later; `.wpd`, `.wp`,
  `.wp5`, `.wp6`, `.wp7` ...) with libwpd.
- Reads Microsoft Works word processor, spreadsheet and database files
  (`.wps`, `.wks`, `.wdb`), Lotus 1-2-3 (`.wk1`, `.wk3`, `.wk4`, `.123`)
  and Quattro Pro (`.wq1`, `.wq2`, `.wb1`, `.wb2`, `.wb3`, `.qpw`) with
  libwps. The same library also reads Write (`.wri`), Word for DOS,
  Multiplan, XyWrite and Pocket Word files, so those convert too.
- Reads Works 7-9 spreadsheets (`.xlr`), which are Excel 97 workbooks
  inside, with a small reader of its own (`src/biff.rs`): values, number
  formats, dates, sheet names and column widths; formulas come across as
  their last values.
- Recognises files by their contents, not their names. A file it cannot
  read gets a plain reason: a password, damage, or what the file really is
  (a newer Word or Excel file, a PDF, plain text...).
- Documents become DOCX, PDF, RTF, HTML or TXT, keeping headings, bold,
  italic, underline, strike-through, super- and subscript, fonts and sizes,
  colours, alignment, indents and spacing, numbered and bulleted lists,
  tables with merged cells, footnotes and endnotes, page breaks, the page
  size and margins, and a header and footer, as far as the readers report
  them.
- Spreadsheets and databases become XLSX or CSV: every sheet, values,
  formulas (with their last values) where they can be written as Excel
  formulas, number formats (fixed, currency, percent, scientific, dates and
  times), bold and italic, alignment, column widths and row heights. CSV
  writes one file per sheet.
- Preview: pick a file in the list to read the converted document, or browse
  the sheets of a workbook, before saving anything.
- Batches: add files or whole folders (searched with their subfolders), save
  next to the originals or into one folder that rebuilds the structure of
  the folders you added. Each file gets its result in the list. Originals
  are never changed and nothing is overwritten: a taken name gets " (2)".
- Password-protected WordPerfect files can be opened by typing the password
  in the preview.
- Keyboard: Ctrl+O adds files, Enter converts, Esc cancels, the arrow keys
  move through the list and Delete removes a file from it.

The PDF writer lays the document out itself with Windows' Times New Roman,
Arial or Courier New (whichever is closest to the original font), embedded
as subsets, and falls back to Segoe UI, Segoe UI Symbol and the East Asian
system fonts for other characters. Footnotes in a PDF are collected at the
end of the document.

## How it works

`native/bridge.cpp` implements librevenge's text and spreadsheet
interfaces and writes each callback as one JSON line. `src/events.rs`
builds a document model from those lines (`src/model.rs`), and the writers
in `src/write/` produce the output files. DOCX and XLSX are written as XML
directly; the PDF writer has its own layout and TrueType subsetting.

Each file is read by a child copy of the app (`--parse <file>`), so a
damaged file that crashes or hangs the reader cannot take the window down;
it is stopped after 90 seconds.

The C++ libraries are vendored under `vendor/` and compiled by `build.rs`
with the `cc` crate, so `cargo build --release` needs only Rust and the
MSVC build tools. See `THIRD_PARTY.md`.

## Install

- Microsoft Store: search for "Legacy Document Converter".
- GitHub Releases: download the installer from the
  [releases page](https://github.com/fredle/legacy-doc-converter/releases).
  It installs per user, without admin rights, and keeps itself up to date.

## Price

Free. Version 1.0 has no limits. The code has an optional one-off unlock
for batches of more than 10 files (`src/license.rs`), switched off until a
licence server exists: no Buy button or licence screen appears.

## Where data lives

Settings (output formats, output folder, the auto-update choice) are in
`%LOCALAPPDATA%\LegacyDocConverter\settings.json`. Nothing else is kept.

## Privacy

No telemetry, no account, no ads. Files are read and converted on the PC and
never uploaded.

Network use:

- A version check against GitHub Releases about once a day, which can be
  turned off in the window ("Automatically update").
- The "What would make this better?" link sends a short note only when you
  press Send: the note, the app's name and version and the platform. No
  file names or contents.

## Building

```
cargo build --release
cargo test --release
cargo run --release -- --shots target/shots           # Store screenshots
cargo run --release -- --shots target/shots --theme dark
pwsh -NoProfile -File assets/make-icon.ps1            # redraw the icon
```

The tests convert every file in `tests/samples/` to every output format
and check that the DOCX and XLSX parts are well-formed XML; the converted
files are left in `target/converted/` to look at.
