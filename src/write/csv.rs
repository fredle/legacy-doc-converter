//! CSV: one file per sheet, values as the source shows them, UTF-8 with a
//! byte order mark so Excel reads accents correctly.

use super::Output;
use crate::model::{Value, Workbook};

fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

pub fn sheet_csv(sheet: &crate::model::Sheet) -> String {
    let (rows, cols) = sheet.extent();
    let mut grid = vec![vec![String::new(); cols as usize]; rows as usize];
    for cell in &sheet.cells {
        // Plain numbers keep full precision; dates, money and percentages
        // read as they did in the source.
        let text = match (&cell.value, &cell.format) {
            (Value::Number(n), crate::model::NumFormat::General) => crate::model::format_number(*n, &Default::default()),
            _ => cell.display(),
        };
        grid[cell.row as usize][cell.col as usize] = text;
    }
    let mut out = String::from("\u{FEFF}");
    for row in grid {
        let line: Vec<String> = row.iter().map(|s| field(s)).collect();
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    out
}

pub fn write(book: &Workbook) -> Vec<Output> {
    let many = book.sheets.len() > 1;
    book.sheets
        .iter()
        .enumerate()
        .map(|(i, sheet)| Output {
            part: (many && i > 0).then(|| sheet.name.clone()),
            extension: "csv",
            bytes: sheet_csv(sheet).into_bytes(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn quotes_fields_and_splits_sheets() {
        let outputs = super::write(&super::super::tests::sample_book());
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].part, None);
        assert_eq!(outputs[1].part.as_deref(), Some("Notes"));
        let text = String::from_utf8(outputs[0].bytes.clone()).unwrap();
        assert_eq!(
            text,
            "\u{FEFF}\"Paper, A4\",4.50\r\n\"Ink \"\"black\"\"\",8\r\n,$12.50\r\n1995-06-30,TRUE\r\n"
        );
    }
}
