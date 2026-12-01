//! From a file on disk to a document and on to new files: what kind of file
//! it is, reading it (in a child process, so a damaged file cannot take the
//! window down), and where the converted files go.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::engine::{self, Detected, Kind, ReadError};
use crate::i18n::{Strings, fill};
use crate::model::Document;
use crate::write::{self, SheetFormat, TextFormat};

/// Extensions picked up when scanning a folder. Files added one by one are
/// read whatever their name; the contents decide.
pub const EXTENSIONS: &[&str] = &[
    "wpd", "wp", "wp4", "wp5", "wp6", "wp7", "wp8", "wpt", "wps", "wks", "wdb", "xlr", "wk1", "wk3", "wk4",
    "123", "wq1", "wq2", "wb1", "wb2", "wb3", "qpw", "wri",
];

/// Larger files than this are not legacy documents.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// How long one file may take to read before it is given up on.
const READ_TIMEOUT: Duration = Duration::from_secs(90);

/// What a file turned out to be when the readers do not know it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Other {
    Empty,
    WordDoc,
    ExcelBook,
    Modern,
    Pdf,
    Rtf,
    PlainText,
    Unknown,
}

/// Why opening or saving a file failed.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Gone,
    Denied,
    WouldReplace,
    NoFont,
    /// The system's own words.
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// Not a format the readers know; says what it looks like instead.
    NotSupported(Other),
    PasswordProtected,
    WrongPassword,
    Damaged,
    TooLarge,
    Unreadable(Why),
    /// The reader crashed or hung on this file.
    ReaderStopped,
    WriteFailed(Why),
}

impl Problem {
    /// One plain sentence for the file list.
    pub fn message(&self, t: &Strings) -> String {
        let why = |w: &Why| match w {
            Why::Gone => t.why_gone.to_owned(),
            Why::Denied => t.why_denied.to_owned(),
            Why::WouldReplace => t.why_replace.to_owned(),
            Why::NoFont => t.why_no_font.to_owned(),
            Why::Other(e) => e.clone(),
        };
        match self {
            Problem::NotSupported(what) => match what {
                Other::Empty => t.o_empty,
                Other::WordDoc => t.o_word,
                Other::ExcelBook => t.o_excel,
                Other::Modern => t.o_modern,
                Other::Pdf => t.o_pdf,
                Other::Rtf => t.o_rtf,
                Other::PlainText => t.o_text,
                Other::Unknown => t.o_unknown,
            }
            .to_owned(),
            Problem::PasswordProtected => t.p_password.to_owned(),
            Problem::WrongPassword => t.p_wrong_password.to_owned(),
            Problem::Damaged => t.p_damaged.to_owned(),
            Problem::TooLarge => t.p_too_large.to_owned(),
            Problem::Unreadable(e) => fill(t.p_unreadable, &[("why", &why(e))]),
            Problem::ReaderStopped => t.p_reader_stopped.to_owned(),
            Problem::WriteFailed(e) => fill(t.p_write_failed, &[("why", &why(e))]),
        }
    }
}

/// What a file is when the readers do not recognise it.
pub fn describe_other(data: &[u8]) -> Other {
    let starts = |magic: &[u8]| data.starts_with(magic);
    let ole = starts(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    let contains = |needle: &str| {
        let wide: Vec<u8> = needle.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        data.windows(wide.len()).any(|w| w == wide.as_slice())
    };
    if data.is_empty() {
        Other::Empty
    } else if ole && contains("WordDocument") {
        Other::WordDoc
    } else if ole && contains("Workbook") {
        Other::ExcelBook
    } else if starts(b"PK\x03\x04") {
        Other::Modern
    } else if starts(b"%PDF") {
        Other::Pdf
    } else if starts(b"{\\rtf") {
        Other::Rtf
    } else if data.iter().take(4096).all(|&b| b == b'\t' || b == b'\n' || b == b'\r' || b >= 0x20) {
        Other::PlainText
    } else {
        Other::Unknown
    }
}

pub fn read_file(path: &Path) -> Result<Vec<u8>, Problem> {
    let meta = std::fs::metadata(path).map_err(|e| Problem::Unreadable(io_message(&e)))?;
    if meta.len() > MAX_BYTES {
        return Err(Problem::TooLarge);
    }
    std::fs::read(path).map_err(|e| Problem::Unreadable(io_message(&e)))
}

fn io_message(e: &std::io::Error) -> Why {
    match e.kind() {
        std::io::ErrorKind::NotFound => Why::Gone,
        std::io::ErrorKind::PermissionDenied => Why::Denied,
        _ => Why::Other(e.to_string()),
    }
}

/// Recognises a file from its contents.
pub fn identify(data: &[u8]) -> Result<Detected, Problem> {
    engine::detect(data).ok_or_else(|| Problem::NotSupported(describe_other(data)))
}

fn from_read_error(e: ReadError, data: &[u8]) -> Problem {
    match e {
        ReadError::NotSupported => Problem::NotSupported(describe_other(data)),
        ReadError::PasswordNeeded | ReadError::EncryptionUnsupported => Problem::PasswordProtected,
        ReadError::WrongPassword => Problem::WrongPassword,
        ReadError::Damaged | ReadError::Failed => Problem::Damaged,
    }
}

/// Reads a file in this process (tests).
#[cfg(test)]
pub fn load_in_process(data: &[u8], password: Option<&str>) -> Result<Document, Problem> {
    let detected = identify(data)?;
    if detected.reader == engine::Reader::WorksXlr {
        return read_xlr(data);
    }
    let events = engine::parse(data, password).map_err(|e| from_read_error(e, data))?;
    Ok(crate::events::build(&events, detected.kind != Kind::Text))
}

/// A Works 7-9 spreadsheet, read by `biff.rs` (plain Rust, so no child).
fn read_xlr(data: &[u8]) -> Result<Document, Problem> {
    let stream = engine::ole_stream(data, "Workbook").ok_or(Problem::Damaged)?;
    crate::biff::read(&stream).map(Document::Sheets).ok_or(Problem::Damaged)
}

// ------------------------------------------------------- the child process

/// Body of `<exe> --parse <file>`: reads the file and writes a status line
/// and the event stream to stdout. A password, if any, comes on stdin.
pub fn run_parse_child(path: &str) -> i32 {
    use std::io::{Read, Write};
    let mut password = String::new();
    let _ = std::io::stdin().read_to_string(&mut password);
    let password = password.trim_end_matches(['\r', '\n']);
    let mut out = std::io::stdout().lock();
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(_) => {
            let _ = writeln!(out, "error unreadable");
            return 1;
        }
    };
    match engine::parse(&data, (!password.is_empty()).then_some(password)) {
        Ok(events) => {
            let _ = writeln!(out, "ok");
            let _ = out.write_all(events.as_bytes());
            let _ = out.flush();
            0
        }
        Err(e) => {
            let _ = writeln!(out, "error {e:?}");
            1
        }
    }
}

/// Reads a file through a child copy of this program.
fn parse_in_child(path: &Path, password: Option<&str>) -> Result<Result<String, ReadError>, Problem> {
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe().map_err(|_| Problem::ReaderStopped)?;
    let mut child = Command::new(exe)
        .arg("--parse")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| Problem::ReaderStopped)?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(password.unwrap_or("").as_bytes());
    }
    let mut stdout = child.stdout.take().ok_or(Problem::ReaderStopped)?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > READ_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Problem::ReaderStopped);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return Err(Problem::ReaderStopped),
        }
    }
    let buf = reader.join().map_err(|_| Problem::ReaderStopped)?;
    let text = String::from_utf8_lossy(&buf);
    let (status, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let status = status.trim();
    if status == "ok" {
        return Ok(Ok(rest.to_owned()));
    }
    let error = match status.strip_prefix("error ") {
        Some("NotSupported") => ReadError::NotSupported,
        Some("PasswordNeeded") => ReadError::PasswordNeeded,
        Some("WrongPassword") => ReadError::WrongPassword,
        Some("EncryptionUnsupported") => ReadError::EncryptionUnsupported,
        Some("Damaged") => ReadError::Damaged,
        Some(_) => ReadError::Failed,
        // No status at all: the child died.
        None => return Err(Problem::ReaderStopped),
    };
    Ok(Err(error))
}

/// Reads and builds a document, in a child process when possible.
pub fn load(path: &Path, password: Option<&str>) -> Result<(Detected, Document), Problem> {
    let data = read_file(path)?;
    let detected = identify(&data)?;
    if detected.needs_password && password.is_none() {
        return Err(Problem::PasswordProtected);
    }
    if detected.reader == engine::Reader::WorksXlr {
        return Ok((detected, read_xlr(&data)?));
    }
    let events = match parse_in_child(path, password) {
        Ok(result) => result.map_err(|e| from_read_error(e, &data))?,
        Err(Problem::ReaderStopped) if cfg!(test) => {
            engine::parse(&data, password).map_err(|e| from_read_error(e, &data))?
        }
        Err(p) => return Err(p),
    };
    Ok((detected, crate::events::build(&events, detected.kind != Kind::Text)))
}

// ------------------------------------------------------------ output paths

/// A file to convert and, when it came from a dropped folder, its folder
/// relative to that one (to rebuild the structure under the output).
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub sub_dir: PathBuf,
}

fn has_known_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Files from dropped or picked paths: files as they are, folders searched
/// with their subfolders for the known extensions.
pub fn collect(paths: &[PathBuf]) -> Vec<Source> {
    let mut out = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut stack = vec![path.clone()];
            let mut found = Vec::new();
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let p = entry.path();
                    let Ok(kind) = entry.file_type() else { continue };
                    if kind.is_dir() {
                        stack.push(p);
                    } else if kind.is_file() && has_known_extension(&p) {
                        found.push(p);
                    }
                }
            }
            found.sort_by_key(|p| p.to_string_lossy().to_lowercase());
            // The dropped folder's own name is kept, so a drop of "Letters"
            // ends up as Output\Letters\...
            let base = path.parent().unwrap_or(path);
            for p in found {
                let sub_dir = p
                    .parent()
                    .and_then(|d| d.strip_prefix(base).ok())
                    .map(Path::to_path_buf)
                    .unwrap_or_default();
                out.push(Source { path: p, sub_dir });
            }
        } else if path.is_file() {
            out.push(Source { path: path.clone(), sub_dir: PathBuf::new() });
        }
    }
    out
}

/// Characters Windows does not allow in file names.
pub fn safe_file_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect();
    cleaned.trim().trim_end_matches('.').to_owned()
}

/// A path that does not exist yet: `name.ext`, else `name (2).ext`, ...
pub fn free_path(dir: &Path, stem: &str, ext: &str, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(|p| !taken(p))
        .expect("some free name")
}

/// Where converted files go.
#[derive(Clone, Debug, PartialEq)]
pub enum Destination {
    /// Beside each original.
    BesideOriginals,
    /// In this folder, with dropped folders' structure rebuilt inside it.
    Folder(PathBuf),
}

pub fn output_dir(source: &Source, dest: &Destination) -> PathBuf {
    match dest {
        Destination::BesideOriginals => source.path.parent().map(Path::to_path_buf).unwrap_or_default(),
        Destination::Folder(root) => root.join(&source.sub_dir),
    }
}

/// Converts one file and saves the result. Returns the files written.
pub fn convert(
    source: &Source,
    dest: &Destination,
    text: TextFormat,
    sheets: SheetFormat,
    password: Option<&str>,
) -> Result<Vec<PathBuf>, Problem> {
    let (_, doc) = load(&source.path, password)?;
    save(&doc, source, dest, text, sheets)
}

pub fn save(doc: &Document, source: &Source, dest: &Destination, text: TextFormat, sheets: SheetFormat) -> Result<Vec<PathBuf>, Problem> {
    let outputs = write::write(doc, text, sheets).map_err(|e| Problem::WriteFailed(if e == write::NO_FONT { Why::NoFont } else { Why::Other(e) }))?;
    let dir = output_dir(source, dest);
    std::fs::create_dir_all(&dir).map_err(|e| Problem::WriteFailed(io_message(&e)))?;
    let stem = source.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Converted".into());
    let mut written = Vec::new();
    for output in outputs {
        let name = match &output.part {
            Some(part) => safe_file_name(&format!("{stem} - {part}")),
            None => safe_file_name(&stem),
        };
        let path = free_path(&dir, &name, output.extension, &|p| p.exists() || written.contains(&p.to_path_buf()));
        // Never write over the original, whatever the names.
        if same_file(&path, &source.path) {
            return Err(Problem::WriteFailed(Why::WouldReplace));
        }
        std::fs::write(&path, &output.bytes).map_err(|e| Problem::WriteFailed(io_message(&e)))?;
        written.push(path);
    }
    Ok(written)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    fn samples() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("samples")
    }

    #[test]
    fn other_formats_are_named_plainly() {
        assert_eq!(describe_other(b"PK\x03\x04rest"), Other::Modern);
        assert_eq!(describe_other(b"%PDF-1.4"), Other::Pdf);
        assert_eq!(describe_other(b"Dear Sir,\r\nThanks."), Other::PlainText);
        assert_eq!(describe_other(&[0, 1, 2, 3, 0xFF]), Other::Unknown);
        assert_eq!(describe_other(b""), Other::Empty);
    }

    #[test]
    fn free_paths_never_reuse_a_name() {
        let taken = |p: &Path| {
            let n = p.file_name().unwrap().to_string_lossy();
            n == "Letter.docx" || n == "Letter (2).docx"
        };
        assert_eq!(free_path(Path::new("C:\\out"), "Letter", "docx", &taken), PathBuf::from("C:\\out\\Letter (3).docx"));
        assert_eq!(free_path(Path::new("C:\\out"), "Memo", "docx", &taken), PathBuf::from("C:\\out\\Memo.docx"));
        assert_eq!(safe_file_name("Q1: \"Plan\"?. "), "Q1_ _Plan__");
    }

    #[test]
    fn folders_keep_their_structure_under_the_output() {
        let tmp = std::env::temp_dir().join(format!("ldc-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("Letters").join("1994")).unwrap();
        std::fs::write(tmp.join("Letters").join("a.wpd"), b"x").unwrap();
        std::fs::write(tmp.join("Letters").join("1994").join("b.WK1"), b"x").unwrap();
        std::fs::write(tmp.join("Letters").join("notes.txt"), b"x").unwrap();
        let found = collect(&[tmp.join("Letters")]);
        assert_eq!(found.len(), 2);
        let b = found.iter().find(|s| s.path.ends_with("b.WK1")).unwrap();
        assert_eq!(b.sub_dir, PathBuf::from("Letters").join("1994"));
        let out = output_dir(b, &Destination::Folder(PathBuf::from("D:\\Out")));
        assert_eq!(out, PathBuf::from("D:\\Out\\Letters\\1994"));
        assert_eq!(output_dir(b, &Destination::BesideOriginals), tmp.join("Letters").join("1994"));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn converting_twice_keeps_both_results_and_the_original() {
        let tmp = std::env::temp_dir().join(format!("ldc-convert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let original = tmp.join("Report.wp");
        std::fs::copy(samples().join("testWordPerfect_5_1.wp"), &original).unwrap();
        let before = std::fs::read(&original).unwrap();
        let source = Source { path: original.clone(), sub_dir: PathBuf::new() };
        let first = convert(&source, &Destination::BesideOriginals, TextFormat::Docx, SheetFormat::Xlsx, None).unwrap();
        let second = convert(&source, &Destination::BesideOriginals, TextFormat::Docx, SheetFormat::Xlsx, None).unwrap();
        assert_eq!(first, vec![tmp.join("Report.docx")]);
        assert_eq!(second, vec![tmp.join("Report (2).docx")]);
        assert_eq!(std::fs::read(&original).unwrap(), before);
        // A file that is not a supported format says what it is instead.
        let other = tmp.join("notes.wpd");
        std::fs::write(&other, b"Just a text file with a misleading name.").unwrap();
        let source = Source { path: other, sub_dir: PathBuf::new() };
        let err = convert(&source, &Destination::BesideOriginals, TextFormat::Docx, SheetFormat::Xlsx, None).unwrap_err();
        assert!(err.message(Lang::En.strings()).contains("plain text"), "{err:?}");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// Every sample converts to every format, and DOCX and XLSX parts are
    /// well-formed XML. Writes the results to target/converted to look at.
    #[test]
    fn every_sample_converts_to_every_format() {
        use crate::write::package::tests::{read_zip, well_formed};
        let out_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("converted");
        let _ = std::fs::remove_dir_all(&out_root);
        let mut converted = 0;
        let mut entries: Vec<_> = std::fs::read_dir(samples()).unwrap().flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let data = std::fs::read(&path).unwrap();
            let expect_fail = name.starts_with("CVE");
            let doc = match load_in_process(&data, None) {
                Ok(doc) => doc,
                Err(e) => {
                    assert!(expect_fail, "{name}: {e:?}");
                    continue;
                }
            };
            let source = Source { path: path.clone(), sub_dir: PathBuf::new() };
            let dest = Destination::Folder(out_root.clone());
            let formats: Vec<(TextFormat, SheetFormat)> = match &doc {
                Document::Text(_) => TextFormat::ALL.iter().map(|t| (*t, SheetFormat::Xlsx)).collect(),
                Document::Sheets(_) => SheetFormat::ALL.iter().map(|s| (TextFormat::Docx, *s)).collect(),
            };
            for (t, s) in formats {
                let written = save(&doc, &source, &dest, t, s).unwrap_or_else(|e| panic!("{name}: {e:?}"));
                for file in written {
                    let bytes = std::fs::read(&file).unwrap();
                    assert!(!bytes.is_empty());
                    let ext = file.extension().unwrap().to_string_lossy().into_owned();
                    if ext == "docx" || ext == "xlsx" {
                        for (part, xml) in read_zip(&bytes) {
                            well_formed(&xml).unwrap_or_else(|e| panic!("{name} {part}: {e}"));
                        }
                    }
                }
            }
            converted += 1;
        }
        assert!(converted >= 40, "{converted} samples converted");
    }
}
