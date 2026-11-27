# Legacy Document Converter - WPD, WPS, 123

Convert old WordPerfect, Works, Lotus 1-2-3 and Quattro Pro files to formats that open today.

## Problem

People and offices hold thousands of documents from WordPerfect, Microsoft Works, Lotus 1-2-3 and Quattro Pro that nothing on a new PC opens. Four single-format converters sit on the Store top-paid chart (#113, #142, #219, #224) with almost no reviews; one reviewer reports 10 conversions and then a $40 charge that the listing did not mention.

## Features (1.0)

- Read WordPerfect documents (.wpd, .wp, .wp5, .wp6, .wp7) with libwpd; Microsoft Works word processor, spreadsheet and database files (.wps, .wks, .xlr, .wdb), Lotus 1-2-3 (.wk1, .wk3, .wk4, .123) and Quattro Pro (.wq1, .wq2, .wb1, .wb2, .wb3, .qpw) with libwps. Both are Document Liberation Project libraries that emit through librevenge
- Vendor the C++ sources (librevenge, libwpd, libwps, boost headers, zlib) inside the repo and compile them from build.rs with the cc crate on the MSVC toolchain, statically linked, so cargo build works on a clean GitHub windows-latest runner with no system installs. Keep their licence files and add THIRD_PARTY.md. Do not install MSYS2, vcpkg or anything system-wide; if vendoring proves impossible, stop and say exactly why
- Text documents convert to DOCX, PDF, RTF, HTML and TXT, keeping headings, bold, italic and underline, fonts and sizes, alignment, lists, tables, footnotes and page breaks as far as the library reports them. Write the DOCX yourself (it is a zip of XML) from the librevenge text callbacks
- Spreadsheets and databases convert to XLSX and CSV: cell values, formulas where the library gives them (else the last value), number formats, column widths, multiple sheets
- Preview pane: pick a file in the list and read the converted document before saving anything
- Batch: drop files or a folder (with subfolders), choose the output format and folder, keep the folder structure, and get a per-file result list with the reason for any failure; never overwrite or delete the originals
- Detect the format from the file contents, not the extension, and say plainly when a file is not one it can read (password-protected, or a different format)
- Free: preview and convert unlimited files one at a time, and batches of up to 10 files. A one-off unlock removes the batch limit. Say so in the listing and in the window before any conversion
- Licence module modelled on C:/devel/code/mp3-converter/src/license.rs (read that file): an Ed25519-signed key checked offline, with its own key prefix LDC1. Leave BUY_URL empty in 1.0, so the limits are off and no Buy or licence UI shows until a licence server exists; embed a well-formed placeholder public key marked to be replaced
- No ads, no account, nothing uploaded; no network use beyond the update check and the feedback box

## Non-goals

- No editing
- No Publisher or Visio files (separate apps)
- No macro conversion
- No Explorer right-click entry in 1.0
- No cloud conversion

## Evidence of demand

- https://apps.microsoft.com/api/Reco/GetComputedProductsList?listName=TopPaid&pgNo=1&noItems=50&filteredCategories=AllProducts&mediaType=apps&gl=US&hl=en-US
