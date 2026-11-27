//! The native readers (libwpd, libwps, through `native/bridge.cpp`).
//!
//! `detect` says what a file is from its bytes; `parse` returns the
//! librevenge event stream, one JSON line per callback, which
//! `events.rs` turns into a document.

use std::ffi::{CString, c_char, c_int, c_void};

unsafe extern "C" {
    fn ldc_detect(
        data: *const u8,
        len: usize,
        family: *mut c_int,
        kind: *mut c_int,
        creator: *mut c_int,
        encrypted: *mut c_int,
    ) -> c_int;
    fn ldc_ole_stream(
        data: *const u8,
        len: usize,
        name: *const c_char,
        sink: extern "C" fn(*mut c_void, *const c_char, usize),
        ctx: *mut c_void,
    ) -> c_int;
    fn ldc_parse(
        data: *const u8,
        len: usize,
        password: *const c_char,
        sink: extern "C" fn(*mut c_void, *const c_char, usize),
        ctx: *mut c_void,
    ) -> c_int;
}

/// Which library reads the file and what it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Detected {
    pub reader: Reader,
    pub kind: Kind,
    pub program: Program,
    pub needs_password: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    WordPerfect,
    Works,
    /// Works 7-9 spreadsheets (.xlr), which are Excel 97 workbooks inside;
    /// read by `biff.rs`.
    WorksXlr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Spreadsheet,
    Database,
}

impl Kind {
    pub fn is_text(self) -> bool {
        self == Kind::Text
    }
}

/// The program that made the file, as the reader reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    WordPerfect,
    Works,
    Lotus,
    QuattroPro,
    Symphony,
    Write,
    DosWord,
    Multiplan,
    XyWrite,
    PocketWord,
    Other,
}

impl Program {
    fn from_wps(creator: c_int) -> Self {
        match creator {
            0 => Program::Works,
            1 => Program::Lotus,
            2 => Program::QuattroPro,
            3 => Program::Symphony,
            4 => Program::Write,
            5 => Program::DosWord,
            6 => Program::Multiplan,
            7 => Program::XyWrite,
            8 => Program::PocketWord,
            _ => Program::Other,
        }
    }

    /// Short name for a list row.
    pub fn label(self) -> &'static str {
        match self {
            Program::WordPerfect => "WordPerfect",
            Program::Works => "Works",
            Program::Lotus => "Lotus 1-2-3",
            Program::QuattroPro => "Quattro Pro",
            Program::Symphony => "Lotus Symphony",
            Program::Write => "Write",
            Program::DosWord => "Word for DOS",
            Program::Multiplan => "Multiplan",
            Program::XyWrite => "XyWrite",
            Program::PocketWord => "Pocket Word",
            Program::Other => "Document",
        }
    }
}

/// Why a file could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    NotSupported,
    PasswordNeeded,
    WrongPassword,
    EncryptionUnsupported,
    Damaged,
    Failed,
}

pub fn detect(data: &[u8]) -> Option<Detected> {
    let (mut family, mut kind, mut creator, mut encrypted) = (0, 0, -1, 0);
    // SAFETY: the pointers are valid for the call; the bridge only reads
    // `data` and writes the four ints.
    let status = unsafe {
        ldc_detect(data.as_ptr(), data.len(), &mut family, &mut kind, &mut creator, &mut encrypted)
    };
    if status != 0 {
        return is_works_xlr(data).then_some(Detected {
            reader: Reader::WorksXlr,
            kind: Kind::Spreadsheet,
            program: Program::Works,
            needs_password: false,
        });
    }
    let reader = match family {
        1 => Reader::WordPerfect,
        2 => Reader::Works,
        _ => return None,
    };
    let kind = match kind {
        1 => Kind::Spreadsheet,
        2 => Kind::Database,
        _ => Kind::Text,
    };
    let program = match reader {
        Reader::WordPerfect => Program::WordPerfect,
        Reader::Works | Reader::WorksXlr => Program::from_wps(creator),
    };
    Some(Detected { reader, kind, program, needs_password: encrypted != 0 })
}

/// One stream of an OLE compound file, if it has it.
pub fn ole_stream(data: &[u8], name: &str) -> Option<Vec<u8>> {
    let name = CString::new(name).ok()?;
    let mut out: Vec<u8> = Vec::new();
    // SAFETY: as for `parse`.
    let status = unsafe {
        ldc_ole_stream(data.as_ptr(), data.len(), name.as_ptr(), collect, &mut out as *mut Vec<u8> as *mut c_void)
    };
    (status == 0).then_some(out)
}

/// A Works spreadsheet saved by Works 7 or later: an OLE file with a
/// "Workbook" stream and Works' own marker stream.
fn is_works_xlr(data: &[u8]) -> bool {
    const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    data.starts_with(&OLE) && ole_stream(data, "WksSSWorkBook").is_some() && ole_stream(data, "Workbook").is_some()
}

extern "C" fn collect(ctx: *mut c_void, bytes: *const c_char, len: usize) {
    // SAFETY: `ctx` is the `Vec<u8>` passed to `ldc_parse` below and `bytes`
    // points at `len` bytes owned by the bridge for the duration of the call.
    unsafe {
        let out = &mut *(ctx as *mut Vec<u8>);
        out.extend_from_slice(std::slice::from_raw_parts(bytes as *const u8, len));
    }
}

/// Reads the file and returns its event stream.
pub fn parse(data: &[u8], password: Option<&str>) -> Result<String, ReadError> {
    let password = password.and_then(|p| CString::new(p).ok());
    let mut out: Vec<u8> = Vec::new();
    // SAFETY: see `collect`; the bridge catches every C++ exception.
    let status = unsafe {
        ldc_parse(
            data.as_ptr(),
            data.len(),
            password.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
            collect,
            &mut out as *mut Vec<u8> as *mut c_void,
        )
    };
    match status {
        0 => Ok(String::from_utf8_lossy(&out).into_owned()),
        1 => Err(ReadError::NotSupported),
        2 => Err(ReadError::PasswordNeeded),
        3 => Err(ReadError::Damaged),
        5 => Err(ReadError::WrongPassword),
        6 => Err(ReadError::EncryptionUnsupported),
        _ => Err(ReadError::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/samples/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn detects_each_family_from_its_bytes() {
        let wp = detect(&sample("WP6.wpd")).unwrap();
        assert_eq!((wp.reader, wp.kind), (Reader::WordPerfect, Kind::Text));
        let works = detect(&sample("Works_4.5.wps")).unwrap();
        assert_eq!((works.program, works.kind), (Program::Works, Kind::Text));
        let lotus = detect(&sample("testLotus123.wk3")).unwrap();
        assert_eq!((lotus.program, lotus.kind), (Program::Lotus, Kind::Spreadsheet));
        let quattro = detect(&sample("testQUATTRO.qpw")).unwrap();
        assert_eq!((quattro.program, quattro.kind), (Program::QuattroPro, Kind::Spreadsheet));
        assert_eq!(detect(b"just some plain text, nothing more"), None);
        let xlr = detect(&sample("testWORKSSpreadsheet7.0.xlr")).unwrap();
        assert_eq!((xlr.reader, xlr.kind), (Reader::WorksXlr, Kind::Spreadsheet));
    }

    /// Writes every sample's event stream to target/events, to look at.
    #[test]
    #[ignore]
    fn dump_events() {
        let dir = format!("{}/target/events", env!("CARGO_MANIFEST_DIR"));
        std::fs::create_dir_all(&dir).unwrap();
        for entry in std::fs::read_dir(format!("{}/tests/samples", env!("CARGO_MANIFEST_DIR"))).unwrap() {
            let path = entry.unwrap().path();
            let data = std::fs::read(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let detected = detect(&data);
            let out = match parse(&data, None) {
                Ok(events) => events,
                Err(e) => format!("ERROR {e:?}"),
            };
            println!("{name}: {detected:?} {} bytes", out.len());
            std::fs::write(format!("{dir}/{name}.jsonl"), out).unwrap();
        }
    }

    #[test]
    fn parse_gives_an_event_stream() {
        let events = parse(&sample("WP6.wpd"), None).unwrap();
        assert!(events.contains("[\"startDocument\""));
        assert!(events.contains("insertText"));
    }
}
