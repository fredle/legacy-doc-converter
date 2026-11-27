//! What a converted file holds, independent of where it came from or where
//! it goes: a text document (paragraphs, runs, tables, notes) or a workbook
//! (sheets of cells). `events.rs` builds these; the writers in `write/` and
//! the preview read them.

#[derive(Clone, Debug, PartialEq)]
pub enum Document {
    Text(TextDoc),
    Sheets(Workbook),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
}

/// Page size and margins in inches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

impl Default for Page {
    fn default() -> Self {
        Self { width: 8.5, height: 11.0, top: 1.0, bottom: 1.0, left: 1.0, right: 1.0 }
    }
}

impl Page {
    /// Width between the margins, in inches.
    pub fn text_width(&self) -> f32 {
        (self.width - self.left - self.right).max(1.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextDoc {
    pub meta: Meta,
    pub page: Page,
    pub header: Vec<Block>,
    pub footer: Vec<Block>,
    pub body: Vec<Block>,
    /// Footnotes and endnotes, referred to by `Run::NoteRef(index)`.
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Para(Para),
    Table(Table),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Para {
    pub runs: Vec<Run>,
    pub align: Align,
    /// Left indent and first-line indent (relative to it), in inches.
    pub indent: f32,
    pub first_line: f32,
    /// Space above and below, in points.
    pub space_before: f32,
    pub space_after: f32,
    /// Line spacing as a multiple (1.0 single, 2.0 double).
    pub line_spacing: f32,
    pub page_break_before: bool,
    /// 1-6 when the source marks the paragraph as a heading or outline level.
    pub heading: Option<u8>,
    pub list: Option<ListItem>,
}

impl Para {
    /// The paragraph's text with tabs as tabs and breaks as new lines.
    pub fn plain_text(&self, notes_as: &dyn Fn(usize) -> String) -> String {
        let mut out = String::new();
        for run in &self.runs {
            match run {
                Run::Text(text, _) => out.push_str(text),
                Run::Tab => out.push('\t'),
                Run::LineBreak => out.push('\n'),
                Run::NoteRef(i) => out.push_str(&notes_as(*i)),
                Run::PageNumber => out.push('#'),
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.runs.iter().all(|r| matches!(r, Run::Text(t, _) if t.is_empty()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub ordered: bool,
    /// 1-based nesting depth.
    pub level: u8,
    /// What is printed before the text: "3.", "b)", a bullet.
    pub label: String,
    /// For numbered items: "1", "a", "A", "i" or "I", the text around the
    /// number, and this item's number.
    pub format: String,
    pub prefix: String,
    pub suffix: String,
    pub number: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Text(String, Style),
    Tab,
    LineBreak,
    NoteRef(usize),
    PageNumber,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub font: Option<String>,
    /// Points.
    pub size: Option<f32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub superscript: bool,
    pub subscript: bool,
    /// Text colour, when not black.
    pub color: Option<[u8; 3]>,
    pub highlight: Option<[u8; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// Column widths in inches; may be empty when the source gives none.
    pub columns: Vec<f32>,
    pub rows: Vec<Vec<Cell>>,
}

impl Table {
    pub fn column_count(&self) -> usize {
        let widest = self
            .rows
            .iter()
            .map(|r| r.iter().map(|c| c.col_span.max(1) as usize).sum::<usize>())
            .max()
            .unwrap_or(0);
        widest.max(self.columns.len()).max(1)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub blocks: Vec<Block>,
    pub col_span: u32,
    pub row_span: u32,
    /// Part of a merged cell that starts above or to the left.
    pub covered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    Footnote,
    Endnote,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub kind: NoteKind,
    pub blocks: Vec<Block>,
}

// ---------------------------------------------------------------- sheets

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workbook {
    pub meta: Meta,
    pub sheets: Vec<Sheet>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub name: String,
    /// Column widths in points, from column 0.
    pub columns: Vec<f32>,
    /// Row heights in points where the source sets them, by row index.
    pub row_heights: Vec<(u32, f32)>,
    /// Cells in row-major order.
    pub cells: Vec<SheetCell>,
}

impl Sheet {
    /// Number of rows and columns that hold anything.
    pub fn extent(&self) -> (u32, u32) {
        let rows = self.cells.iter().map(|c| c.row + 1).max().unwrap_or(0);
        let cols = self.cells.iter().map(|c| c.col + 1).max().unwrap_or(0);
        (rows, cols)
    }

    /// The cells as a dense grid of display strings, for CSV and preview.
    pub fn grid(&self, max_rows: u32) -> Vec<Vec<String>> {
        let (rows, cols) = self.extent();
        let rows = rows.min(max_rows);
        let mut grid = vec![vec![String::new(); cols as usize]; rows as usize];
        for cell in &self.cells {
            if cell.row < rows {
                grid[cell.row as usize][cell.col as usize] = cell.display();
            }
        }
        grid
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
}

/// How a number is shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum NumFormat {
    #[default]
    General,
    Fixed { decimals: u8, grouping: bool },
    Percent { decimals: u8 },
    Currency { symbol: String, decimals: u8 },
    Scientific { decimals: u8 },
    /// A date or time; `code` is an Excel format code such as "yyyy-mm-dd".
    DateTime { code: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SheetCell {
    pub row: u32,
    pub col: u32,
    pub value: Value,
    /// Excel-style formula without the leading "=", when it can be written.
    pub formula: Option<String>,
    pub format: NumFormat,
    pub bold: bool,
    pub italic: bool,
    pub align: Option<Align>,
}

impl SheetCell {
    pub fn display(&self) -> String {
        match &self.value {
            Value::Empty => String::new(),
            Value::Text(t) => t.clone(),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
            Value::Number(n) => format_number(*n, &self.format),
        }
    }
}

/// Column letters for a 0-based index: 0 is A, 26 is AA.
pub fn column_name(mut col: u32) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

/// Days since 1899-12-30 (Excel's serial date) for a calendar date.
pub fn date_serial(year: i32, month: u32, day: u32) -> f64 {
    // Days from civil, Howard Hinnant's algorithm.
    let y = if month <= 2 { year - 1 } else { year } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_since_1970 = era * 146_097 + doe - 719_468;
    (days_since_1970 + 25_569) as f64
}

/// The calendar date of an Excel serial date.
pub fn serial_to_date(serial: f64) -> (i32, u32, u32) {
    let z = serial.floor() as i64 - 25_569 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

fn group_thousands(digits: &str) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn fixed(n: f64, decimals: u8, grouping: bool) -> String {
    let s = format!("{:.*}", decimals as usize, n.abs());
    let (int, frac) = s.split_once('.').map_or((s.as_str(), None), |(a, b)| (a, Some(b)));
    let int = if grouping { group_thousands(int) } else { int.to_owned() };
    let sign = if n < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') { "-" } else { "" };
    match frac {
        Some(f) => format!("{sign}{int}.{f}"),
        None => format!("{sign}{int}"),
    }
}

/// Up to 10 significant digits, no trailing zeros: how a spreadsheet shows
/// a number in a General cell.
fn general(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if n.abs() >= 1e11 || n.abs() < 1e-9 {
        return format!("{n:.5E}");
    }
    let digits = (10 - (n.abs().log10().floor() as i32 + 1)).clamp(0, 10) as usize;
    let s = format!("{n:.digits$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

pub fn format_number(n: f64, format: &NumFormat) -> String {
    if !n.is_finite() {
        return String::new();
    }
    match format {
        NumFormat::General => general(n),
        NumFormat::Fixed { decimals, grouping } => fixed(n, *decimals, *grouping),
        NumFormat::Percent { decimals } => format!("{}%", fixed(n * 100.0, *decimals, false)),
        NumFormat::Currency { symbol, decimals } => {
            let body = fixed(n.abs(), *decimals, true);
            if n < 0.0 { format!("-{symbol}{body}") } else { format!("{symbol}{body}") }
        }
        NumFormat::Scientific { decimals } => {
            let s = format!("{:.*E}", *decimals as usize, n);
            // Rust writes 1.5E3; spreadsheets write 1.5E+03.
            match s.split_once('E') {
                Some((m, e)) => {
                    let exp: i32 = e.parse().unwrap_or(0);
                    format!("{m}E{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
                }
                None => s,
            }
        }
        NumFormat::DateTime { code } => format_datetime(n, code),
    }
}

/// Shows a serial date/time with a small subset of Excel format codes:
/// yyyy yy mmmm mmm mm m dd d hh h mm ss AM/PM.
pub fn format_datetime(serial: f64, code: &str) -> String {
    let (y, mo, d) = serial_to_date(serial);
    let secs = ((serial - serial.floor()) * 86_400.0).round() as u32;
    let (mut h, mi, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    let ampm = code.contains("AM/PM");
    let pm = h >= 12;
    if ampm {
        h %= 12;
        if h == 0 {
            h = 12;
        }
    }
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    let month_name = MONTHS[(mo as usize).clamp(1, 12) - 1];
    let mut out = String::new();
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    // "m" after an hour means minutes.
    let mut last_was_hour = false;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        match c {
            'y' => {
                if run >= 3 { out += &format!("{y:04}") } else { out += &format!("{:02}", y.rem_euclid(100)) }
                last_was_hour = false;
            }
            'm' if last_was_hour => {
                out += &format!("{mi:02}");
                last_was_hour = false;
            }
            'm' => match run {
                1 => out += &mo.to_string(),
                2 => out += &format!("{mo:02}"),
                3 => out += &month_name[..3],
                _ => out += month_name,
            },
            'd' => {
                if run >= 2 { out += &format!("{d:02}") } else { out += &d.to_string() }
                last_was_hour = false;
            }
            'h' => {
                if run >= 2 { out += &format!("{h:02}") } else { out += &h.to_string() }
                last_was_hour = true;
            }
            's' => out += &format!("{s:02}"),
            'A' if code[code.char_indices().nth(i).map_or(0, |(b, _)| b)..].starts_with("AM/PM") => {
                out += if pm { "PM" } else { "AM" };
                i += 5;
                continue;
            }
            '"' | '\\' => {}
            _ => {
                for _ in 0..run {
                    out.push(c);
                }
            }
        }
        i += run;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_names_roll_over_like_spreadsheets() {
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(701), "ZZ");
        assert_eq!(column_name(702), "AAA");
    }

    #[test]
    fn serial_dates_round_trip() {
        assert_eq!(date_serial(1900, 3, 1), 61.0);
        assert_eq!(date_serial(2000, 2, 1), 36557.0);
        assert_eq!(serial_to_date(36557.0), (2000, 2, 1));
        assert_eq!(serial_to_date(date_serial(1987, 12, 31)), (1987, 12, 31));
    }

    #[test]
    fn numbers_format_like_the_source() {
        assert_eq!(format_number(1234.5, &NumFormat::General), "1234.5");
        assert_eq!(format_number(1.0 / 3.0, &NumFormat::General), "0.3333333333");
        assert_eq!(format_number(1234.5, &NumFormat::Fixed { decimals: 2, grouping: true }), "1,234.50");
        assert_eq!(format_number(-0.004, &NumFormat::Fixed { decimals: 2, grouping: false }), "0.00");
        assert_eq!(format_number(0.125, &NumFormat::Percent { decimals: 1 }), "12.5%");
        assert_eq!(
            format_number(-1500.0, &NumFormat::Currency { symbol: "$".into(), decimals: 2 }),
            "-$1,500.00"
        );
        assert_eq!(format_number(1500.0, &NumFormat::Scientific { decimals: 2 }), "1.50E+03");
        let date = date_serial(2000, 2, 1);
        assert_eq!(format_number(date, &NumFormat::DateTime { code: "yyyy-mm-dd".into() }), "2000-02-01");
        assert_eq!(format_number(date, &NumFormat::DateTime { code: "d mmm yyyy".into() }), "1 Feb 2000");
        assert_eq!(format_number(0.75, &NumFormat::DateTime { code: "h:mm AM/PM".into() }), "6:00 PM");
        assert_eq!(format_number(0.5 + 61.0 / 86400.0, &NumFormat::DateTime { code: "hh:mm:ss".into() }), "12:01:01");
    }
}
