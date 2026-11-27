//! XLSX (Office Open XML spreadsheet): every sheet with its values,
//! formulas (with the last calculated value), number formats, bold and
//! italic, alignment, column widths and row heights.

use std::collections::HashMap;

use super::xml_escape as esc;
use crate::model::{Align, NumFormat, Sheet, Value, Workbook, column_name};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAX_ROWS: u32 = 1_048_576;
const MAX_COLS: u32 = 16_384;

/// Excel's format code for a number format, or None for General.
pub fn format_code(f: &NumFormat) -> Option<String> {
    let decimals = |d: u8| if d == 0 { String::new() } else { format!(".{}", "0".repeat(d as usize)) };
    Some(match f {
        NumFormat::General => return None,
        NumFormat::Fixed { decimals: d, grouping } => format!("{}{}", if *grouping { "#,##0" } else { "0" }, decimals(*d)),
        NumFormat::Percent { decimals: d } => format!("0{}%", decimals(*d)),
        NumFormat::Currency { symbol, decimals: d } => {
            format!("\"{}\"#,##0{}", symbol.replace('"', ""), decimals(*d))
        }
        NumFormat::Scientific { decimals: d } => format!("0{}E+00", decimals(*d)),
        NumFormat::DateTime { code } => code.clone(),
    })
}

/// Sheet names Excel accepts: no []:*?/\, at most 31 characters, unique.
pub fn sheet_names(sheets: &[Sheet]) -> Vec<String> {
    let mut used: Vec<String> = Vec::new();
    sheets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut name: String = s
                .name
                .chars()
                .filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\') && !c.is_control())
                .collect();
            name = name.trim().trim_matches('\'').to_owned();
            if name.is_empty() {
                name = format!("Sheet{}", i + 1);
            }
            let base: String = name.chars().take(31).collect();
            let mut candidate = base.clone();
            let mut n = 2;
            while used.iter().any(|u| u.eq_ignore_ascii_case(&candidate)) {
                let suffix = format!(" ({n})");
                candidate = format!("{}{suffix}", base.chars().take(31 - suffix.len()).collect::<String>());
                n += 1;
            }
            used.push(candidate.clone());
            candidate
        })
        .collect()
}

/// Rewrites sheet references in a formula to the names written; None if it
/// refers to a sheet that is not in the workbook.
fn fix_sheet_refs(formula: &str, renames: &[(String, String)]) -> Option<String> {
    let mut out = String::new();
    let mut rest = formula;
    while let Some(start) = rest.find('\'') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        // Find the closing quote, skipping doubled quotes.
        let mut end = None;
        let bytes = after.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                end = Some(i);
                break;
            }
            i += 1;
        }
        let end = end?;
        let quoted = after[..end].replace("''", "'");
        let tail = &after[end + 1..];
        if tail.starts_with('!') {
            let (_, new) = renames.iter().find(|(old, _)| *old == quoted)?;
            out.push_str(&format!("'{}'", new.replace('\'', "''")));
        } else {
            out.push_str(&format!("'{}'", after[..end].to_owned()));
        }
        rest = tail;
    }
    out.push_str(rest);
    Some(out)
}

/// Excel column width (characters) for a width in points.
fn column_width(points: f32) -> f32 {
    let pixels = points * 96.0 / 72.0;
    (((pixels - 5.0) / 7.0).max(1.0) * 100.0).round() / 100.0
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct XfKey {
    num_fmt: u32,
    font: u32,
    align: Option<&'static str>,
}

struct Styles {
    codes: Vec<String>,
    xfs: Vec<XfKey>,
    index: HashMap<XfKey, usize>,
}

impl Styles {
    fn new() -> Self {
        let default = XfKey { num_fmt: 0, font: 0, align: None };
        Self { codes: Vec::new(), xfs: vec![default.clone()], index: HashMap::from([(default, 0)]) }
    }

    fn xf(&mut self, format: &NumFormat, bold: bool, italic: bool, align: Option<Align>) -> usize {
        let num_fmt = match format_code(format) {
            None => 0,
            Some(code) => {
                let i = self.codes.iter().position(|c| *c == code).unwrap_or_else(|| {
                    self.codes.push(code);
                    self.codes.len() - 1
                });
                164 + i as u32
            }
        };
        let align = match align {
            Some(Align::Center) => Some("center"),
            Some(Align::Right) => Some("right"),
            Some(Align::Justify) => Some("justify"),
            _ => None,
        };
        let key = XfKey { num_fmt, font: u32::from(bold) + 2 * u32::from(italic), align };
        if let Some(&i) = self.index.get(&key) {
            return i;
        }
        self.xfs.push(key.clone());
        self.index.insert(key, self.xfs.len() - 1);
        self.xfs.len() - 1
    }

    fn xml(&self) -> String {
        let mut out = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"{MAIN_NS}\">");
        if !self.codes.is_empty() {
            out += &format!("<numFmts count=\"{}\">", self.codes.len());
            for (i, code) in self.codes.iter().enumerate() {
                out += &format!("<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 164 + i, esc(code));
            }
            out += "</numFmts>";
        }
        out += "<fonts count=\"4\">";
        for (b, i) in [(false, false), (true, false), (false, true), (true, true)] {
            out += "<font>";
            if b {
                out += "<b/>";
            }
            if i {
                out += "<i/>";
            }
            out += "<sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font>";
        }
        out += "</fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
                <borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
                <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>";
        out += &format!("<cellXfs count=\"{}\">", self.xfs.len());
        for xf in &self.xfs {
            let mut attrs = format!("numFmtId=\"{}\" fontId=\"{}\" fillId=\"0\" borderId=\"0\" xfId=\"0\"", xf.num_fmt, xf.font);
            if xf.num_fmt != 0 {
                attrs += " applyNumberFormat=\"1\"";
            }
            if xf.font != 0 {
                attrs += " applyFont=\"1\"";
            }
            match xf.align {
                Some(a) => out += &format!("<xf {attrs} applyAlignment=\"1\"><alignment horizontal=\"{a}\"/></xf>"),
                None => out += &format!("<xf {attrs}/>"),
            }
        }
        out += "</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>";
        out
    }
}

fn number(n: f64) -> String {
    // Shortest text that reads back as the same f64.
    let s = format!("{n}");
    if s.contains('e') { format!("{n:E}") } else { s }
}

fn sheet_xml(sheet: &Sheet, styles: &mut Styles, renames: &[(String, String)]) -> String {
    let mut out = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"{MAIN_NS}\" xmlns:r=\"{REL}\">");
    let (rows, cols) = sheet.extent();
    if rows > 0 && cols > 0 {
        out += &format!("<dimension ref=\"A1:{}{}\"/>", column_name(cols.min(MAX_COLS) - 1), rows.min(MAX_ROWS));
    }
    out += "<sheetFormatPr defaultRowHeight=\"15\"/>";
    let widths: Vec<f32> = sheet.columns.iter().take(MAX_COLS as usize).map(|w| column_width(*w)).collect();
    if !widths.is_empty() {
        out += "<cols>";
        let mut start = 0;
        for i in 1..=widths.len() {
            if i == widths.len() || widths[i] != widths[start] {
                out += &format!("<col min=\"{}\" max=\"{i}\" width=\"{}\" customWidth=\"1\"/>", start + 1, widths[start]);
                start = i;
            }
        }
        out += "</cols>";
    }
    out += "<sheetData>";
    let heights: HashMap<u32, f32> = sheet.row_heights.iter().copied().collect();
    let mut cells = sheet.cells.iter().filter(|c| c.row < MAX_ROWS && c.col < MAX_COLS).peekable();
    while let Some(first) = cells.peek() {
        let row = first.row;
        let height = heights.get(&row).filter(|h| (**h - 15.0).abs() > 0.5 && **h > 0.0 && **h < 409.0);
        match height {
            Some(h) => out += &format!("<row r=\"{}\" ht=\"{h}\" customHeight=\"1\">", row + 1),
            None => out += &format!("<row r=\"{}\">", row + 1),
        }
        while let Some(cell) = cells.next_if(|c| c.row == row) {
            let r = format!("{}{}", column_name(cell.col), row + 1);
            let s = styles.xf(&cell.format, cell.bold, cell.italic, cell.align);
            let style = if s == 0 { String::new() } else { format!(" s=\"{s}\"") };
            let formula = cell
                .formula
                .as_deref()
                .and_then(|f| fix_sheet_refs(f, renames))
                .map(|f| format!("<f>{}</f>", esc(&f)))
                .unwrap_or_default();
            match &cell.value {
                Value::Number(n) => out += &format!("<c r=\"{r}\"{style}>{formula}<v>{}</v></c>", number(*n)),
                Value::Bool(b) => out += &format!("<c r=\"{r}\"{style} t=\"b\">{formula}<v>{}</v></c>", u8::from(*b)),
                Value::Text(t) => {
                    let t: String = t.chars().take(32_767).collect();
                    if formula.is_empty() {
                        out += &format!("<c r=\"{r}\"{style} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", esc(&t));
                    } else {
                        out += &format!("<c r=\"{r}\"{style} t=\"str\">{formula}<v>{}</v></c>", esc(&t));
                    }
                }
                Value::Empty => {
                    if !formula.is_empty() {
                        out += &format!("<c r=\"{r}\"{style}>{formula}</c>");
                    }
                }
            }
        }
        out += "</row>";
    }
    out += "</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>";
    out
}

pub fn write(book: &Workbook) -> Result<Vec<u8>, String> {
    let names = sheet_names(&book.sheets);
    let renames: Vec<(String, String)> = book.sheets.iter().map(|s| s.name.clone()).zip(names.iter().cloned()).collect();
    let mut styles = Styles::new();
    let sheets: Vec<String> = book.sheets.iter().map(|s| sheet_xml(s, &mut styles, &renames)).collect();

    let mut workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"{MAIN_NS}\" xmlns:r=\"{REL}\"><bookViews><workbookView/></bookViews><sheets>"
    );
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\
         <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
    );
    for (i, name) in names.iter().enumerate() {
        let n = i + 1;
        workbook += &format!("<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", esc(name));
        rels += &format!("<Relationship Id=\"rId{n}\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>");
        types += &format!(
            "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        );
    }
    workbook += "</sheets></workbook>";
    rels += &format!("<Relationship Id=\"rIdStyles\" Type=\"{REL}/styles\" Target=\"styles.xml\"/></Relationships>");
    types += "</Types>";
    let root_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
         </Relationships>"
    );
    let mut core = String::new();
    if let Some(t) = &book.meta.title {
        core += &format!("<dc:title>{}</dc:title>", esc(t));
    }
    if let Some(a) = &book.meta.author {
        core += &format!("<dc:creator>{}</dc:creator>", esc(a));
    }
    let core = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties \
         xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\">{core}</cp:coreProperties>"
    );

    let mut parts: Vec<(String, String)> = vec![
        ("[Content_Types].xml".into(), types),
        ("_rels/.rels".into(), root_rels),
        ("docProps/core.xml".into(), core),
        ("xl/workbook.xml".into(), workbook),
        ("xl/_rels/workbook.xml.rels".into(), rels),
        ("xl/styles.xml".into(), styles.xml()),
    ];
    for (i, sheet) in sheets.into_iter().enumerate() {
        parts.push((format!("xl/worksheets/sheet{}.xml", i + 1), sheet));
    }
    let refs: Vec<(&str, String)> = parts.iter().map(|(n, t)| (n.as_str(), t.clone())).collect();
    super::package::pack(&refs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::package::tests::{read_zip, well_formed};

    #[test]
    fn format_codes_match_excel() {
        assert_eq!(format_code(&NumFormat::General), None);
        assert_eq!(format_code(&NumFormat::Fixed { decimals: 2, grouping: true }).unwrap(), "#,##0.00");
        assert_eq!(format_code(&NumFormat::Percent { decimals: 0 }).unwrap(), "0%");
        assert_eq!(format_code(&NumFormat::Currency { symbol: "£".into(), decimals: 2 }).unwrap(), "\"£\"#,##0.00");
        assert_eq!(format_code(&NumFormat::Scientific { decimals: 1 }).unwrap(), "0.0E+00");
    }

    #[test]
    fn sheet_names_are_cleaned_and_unique() {
        let sheet = |n: &str| Sheet { name: n.into(), ..Default::default() };
        let names = sheet_names(&[sheet("A/B"), sheet("a/b"), sheet(""), sheet(&"x".repeat(40))]);
        assert_eq!(names, vec!["AB".to_owned(), "ab (2)".into(), "Sheet3".into(), "x".repeat(31)]);
    }

    #[test]
    fn formulas_follow_renamed_sheets_and_drop_missing_ones() {
        let renames = vec![("Q1/Q2".to_owned(), "Q1Q2".to_owned()), ("It's".to_owned(), "It's".to_owned())];
        assert_eq!(fix_sheet_refs("SUM('Q1/Q2'!A1:B2)*2", &renames).as_deref(), Some("SUM('Q1Q2'!A1:B2)*2"));
        assert_eq!(fix_sheet_refs("'It''s'!A1", &renames).as_deref(), Some("'It''s'!A1"));
        assert_eq!(fix_sheet_refs("'Gone'!A1", &renames), None);
        assert_eq!(fix_sheet_refs("A1+1", &renames).as_deref(), Some("A1+1"));
    }

    #[test]
    fn writes_a_well_formed_workbook() {
        let bytes = write(&super::super::tests::sample_book()).unwrap();
        let parts = read_zip(&bytes);
        for (name, text) in &parts {
            well_formed(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let sheet = &parts.iter().find(|(n, _)| n == "xl/worksheets/sheet1.xml").unwrap().1;
        assert!(sheet.contains("<c r=\"A1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">Paper, A4</t></is></c>"));
        assert!(sheet.contains("<f>SUM(B1:B2)</f><v>12.5</v>"));
        assert!(sheet.contains("t=\"b\"><v>1</v>"));
        assert!(sheet.contains("<col min=\"1\" max=\"1\" width=\"16.43\" customWidth=\"1\"/>"));
        let styles = &parts.iter().find(|(n, _)| n == "xl/styles.xml").unwrap().1;
        assert!(styles.contains("formatCode=\"yyyy-mm-dd\""));
        let workbook = &parts.iter().find(|(n, _)| n == "xl/workbook.xml").unwrap().1;
        assert!(workbook.contains("<sheet name=\"Notes\" sheetId=\"2\" r:id=\"rId2\"/>"));
    }
}
