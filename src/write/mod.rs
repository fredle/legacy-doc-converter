//! Writers: a `model::Document` to the bytes of a modern file.

mod csv;
mod docx;
mod font;
mod html;
mod pdf;
mod rtf;
pub(crate) mod package;
mod txt;

/// The error for a PDF when Windows has no usable font; the app words it per language.
pub const NO_FONT: &str = "no usable font";
mod xlsx;

use crate::model::{Document, Para, Run};

/// What a text document can become.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub enum TextFormat {
    #[default]
    Docx,
    Pdf,
    Rtf,
    Html,
    Txt,
}

/// What a spreadsheet or database can become.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub enum SheetFormat {
    #[default]
    Xlsx,
    Csv,
}

impl TextFormat {
    pub const ALL: [TextFormat; 5] = [TextFormat::Docx, TextFormat::Pdf, TextFormat::Rtf, TextFormat::Html, TextFormat::Txt];

    pub fn label(self) -> &'static str {
        match self {
            TextFormat::Docx => "DOCX",
            TextFormat::Pdf => "PDF",
            TextFormat::Rtf => "RTF",
            TextFormat::Html => "HTML",
            TextFormat::Txt => "TXT",
        }
    }
}

impl SheetFormat {
    pub const ALL: [SheetFormat; 2] = [SheetFormat::Xlsx, SheetFormat::Csv];

    pub fn label(self) -> &'static str {
        match self {
            SheetFormat::Xlsx => "XLSX",
            SheetFormat::Csv => "CSV",
        }
    }
}

/// One file to save. `part` names an extra file for formats that hold one
/// table each (a CSV per sheet after the first).
pub struct Output {
    pub part: Option<String>,
    pub extension: &'static str,
    pub bytes: Vec<u8>,
}

/// Writes `doc` in the chosen format for its kind.
pub fn write(doc: &Document, text: TextFormat, sheets: SheetFormat) -> Result<Vec<Output>, String> {
    let one = |extension, bytes| Ok(vec![Output { part: None, extension, bytes }]);
    match doc {
        Document::Text(d) => match text {
            TextFormat::Docx => one("docx", docx::write(d)?),
            TextFormat::Pdf => one("pdf", pdf::write(d)?),
            TextFormat::Rtf => one("rtf", rtf::write(d).into_bytes()),
            TextFormat::Html => one("html", html::write(d).into_bytes()),
            TextFormat::Txt => one("txt", txt::write(d).into_bytes()),
        },
        Document::Sheets(book) => match sheets {
            SheetFormat::Xlsx => one("xlsx", xlsx::write(book)?),
            SheetFormat::Csv => Ok(csv::write(book)),
        },
    }
}

/// Text safe inside XML: escaped, and without the control characters XML
/// does not allow (old files carry plenty of them).
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The footnote marks used in plain outputs: 1, 2, 3...
fn note_mark(index: usize) -> String {
    (index + 1).to_string()
}

/// A paragraph's text with its list label in front.
fn para_text(p: &Para) -> String {
    let mut text = String::new();
    if let Some(item) = &p.list {
        text.push_str(&"    ".repeat(item.level.saturating_sub(1) as usize));
        text.push_str(&item.label);
        text.push(' ');
    }
    text.push_str(&p.plain_text(&|i| format!("[{}]", note_mark(i))));
    text
}

/// Paragraphs of some blocks, with tables read row by row (cells joined
/// by tabs), for places that show text without table layout.
pub fn flatten_paras(blocks: &[crate::model::Block]) -> Vec<Para> {
    use crate::model::Block;
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Para(p) => out.push(p.clone()),
            Block::Table(t) => {
                for row in &t.rows {
                    let mut runs = Vec::new();
                    for cell in row.iter().filter(|c| !c.covered) {
                        if !runs.is_empty() {
                            runs.push(Run::Tab);
                        }
                        for p in flatten_paras(&cell.blocks) {
                            runs.extend(p.runs);
                        }
                    }
                    out.push(Para { runs, line_spacing: 1.0, ..Default::default() });
                }
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::*;

    /// A small document that uses every feature the writers handle.
    pub fn sample_doc() -> TextDoc {
        let bold = Style { bold: true, size: Some(16.0), font: Some("Arial".into()), ..Default::default() };
        let plain = Style::default();
        let para = |runs: Vec<Run>| Para { runs, line_spacing: 1.0, ..Default::default() };
        let mut title = para(vec![Run::Text("Quarterly <report> & notes".into(), bold)]);
        title.align = Align::Center;
        title.heading = Some(1);
        let body = para(vec![
            Run::Text("Sales rose ".into(), plain.clone()),
            Run::Text("sharply".into(), Style { italic: true, underline: true, ..Default::default() }),
            Run::NoteRef(0),
            Run::Tab,
            Run::Text("café, naïve, 東京".into(), plain.clone()),
            Run::LineBreak,
            Run::Text("second line".into(), Style { color: Some([200, 0, 0]), ..Default::default() }),
        ]);
        let mut item = para(vec![Run::Text("first point".into(), plain.clone())]);
        item.list = Some(ListItem {
            ordered: true,
            level: 1,
            label: "1.".into(),
            format: "1".into(),
            prefix: String::new(),
            suffix: ".".into(),
            number: 1,
        });
        let mut broken = para(vec![Run::Text("After the break".into(), plain.clone())]);
        broken.page_break_before = true;
        let cell = |t: &str| Cell {
            blocks: vec![Block::Para(para(vec![Run::Text(t.into(), Style::default())]))],
            col_span: 1,
            row_span: 1,
            covered: false,
        };
        let table = Table { columns: vec![2.0, 1.0], rows: vec![vec![cell("Item"), cell("Cost")], vec![cell("Paper"), cell("4.50")]] };
        TextDoc {
            meta: Meta { title: Some("Report".into()), author: Some("A. Writer".into()), subject: None },
            page: Page::default(),
            header: vec![Block::Para(para(vec![Run::Text("Page ".into(), plain.clone()), Run::PageNumber]))],
            footer: vec![],
            body: vec![Block::Para(title), Block::Para(body), Block::Para(item), Block::Table(table), Block::Para(broken)],
            notes: vec![Note { kind: NoteKind::Footnote, blocks: vec![Block::Para(para(vec![Run::Text("Source: ledger.".into(), plain)]))] }],
        }
    }

    pub fn sample_book() -> Workbook {
        let cell = |row, col, value, format| SheetCell { row, col, value, formula: None, format, bold: false, italic: false, align: None };
        let mut total = cell(2, 1, Value::Number(12.5), NumFormat::Currency { symbol: "$".into(), decimals: 2 });
        total.formula = Some("SUM(B1:B2)".into());
        Workbook {
            meta: Meta::default(),
            sheets: vec![
                Sheet {
                    name: "Costs".into(),
                    columns: vec![90.0, 60.0],
                    row_heights: vec![],
                    cells: vec![
                        cell(0, 0, Value::Text("Paper, A4".into()), NumFormat::General),
                        cell(0, 1, Value::Number(4.5), NumFormat::Fixed { decimals: 2, grouping: false }),
                        cell(1, 0, Value::Text("Ink \"black\"".into()), NumFormat::General),
                        cell(1, 1, Value::Number(8.0), NumFormat::General),
                        total,
                        cell(3, 0, Value::Number(date_serial(1995, 6, 30)), NumFormat::DateTime { code: "yyyy-mm-dd".into() }),
                        cell(3, 1, Value::Bool(true), NumFormat::General),
                    ],
                },
                Sheet { name: "Notes".into(), cells: vec![cell(0, 0, Value::Text("ok".into()), NumFormat::General)], ..Default::default() },
            ],
        }
    }

    #[test]
    fn xml_escape_drops_control_characters() {
        assert_eq!(xml_escape("a<b>&\"c\u{1}\u{7}d\te"), "a&lt;b&gt;&amp;&quot;cd\te");
    }
}
