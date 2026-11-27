//! Works 7, 8 and 9 save spreadsheets (.xlr) as Excel 97 workbooks: a
//! "Workbook" stream of BIFF8 records inside an OLE file. libwps does not
//! read these, so this reads the cell values, number formats, sheet names
//! and column widths itself. Formulas come across as their last values.

use std::collections::HashMap;

use crate::model::*;

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn f64_at(d: &[u8], at: usize) -> Option<f64> {
    Some(f64::from_le_bytes(d.get(at..at + 8)?.try_into().ok()?))
}

/// An RK number: a compressed integer or float, maybe divided by 100.
fn rk(v: u32) -> f64 {
    let n = if v & 2 != 0 {
        ((v as i32) >> 2) as f64
    } else {
        f64::from_bits(((v & 0xFFFF_FFFC) as u64) << 32)
    };
    if v & 1 != 0 { n / 100.0 } else { n }
}

/// Reads characters of a BIFF8 string that may run across CONTINUE
/// records: each piece starts with its own "high byte" flag.
struct Pieces<'a> {
    parts: &'a [&'a [u8]],
    part: usize,
    at: usize,
}

impl<'a> Pieces<'a> {
    fn byte(&mut self) -> Option<u8> {
        while self.at >= self.parts.get(self.part)?.len() {
            self.part += 1;
            self.at = 0;
        }
        let b = self.parts[self.part][self.at];
        self.at += 1;
        Some(b)
    }

    fn take(&mut self, n: usize) -> Option<Vec<u8>> {
        (0..n).map(|_| self.byte()).collect()
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes([self.byte()?, self.byte()?, self.byte()?, self.byte()?]))
    }

    /// A string of `count` characters, honouring the flag byte at the start
    /// of each continuation.
    fn chars(&mut self, count: usize, mut wide: bool) -> Option<String> {
        let mut units: Vec<u16> = Vec::with_capacity(count);
        while units.len() < count {
            if self.at >= self.parts.get(self.part)?.len() {
                self.part += 1;
                self.at = 0;
                wide = self.byte()? & 1 != 0;
                continue;
            }
            units.push(if wide { self.u16()? } else { self.byte()? as u16 });
        }
        Some(String::from_utf16_lossy(&units))
    }

    /// XLUnicodeRichExtendedString, as in the shared string table.
    fn rich_string(&mut self) -> Option<String> {
        let count = self.u16()? as usize;
        let flags = self.byte()?;
        let runs = if flags & 0x08 != 0 { self.u16()? as usize } else { 0 };
        let ext = if flags & 0x04 != 0 { self.u32()? as usize } else { 0 };
        let s = self.chars(count, flags & 1 != 0)?;
        self.take(4 * runs + ext)?;
        Some(s)
    }
}

/// XLUnicodeString (16-bit count) or ShortXLUnicodeString (8-bit count).
fn plain_string(d: &[u8], at: usize, short: bool) -> Option<String> {
    let (count, flags_at) = if short { (*d.get(at)? as usize, at + 1) } else { (u16_at(d, at)? as usize, at + 2) };
    let wide = d.get(flags_at)? & 1 != 0;
    let start = flags_at + 1;
    if wide {
        let bytes = d.get(start..start + 2 * count)?;
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some(String::from_utf16_lossy(&units))
    } else {
        Some(d.get(start..start + count)?.iter().map(|&b| b as char).collect())
    }
}

/// Our number format for an Excel format code.
pub fn num_format(code: &str) -> NumFormat {
    // Only the positive section matters for display.
    let first = code.split(';').next().unwrap_or("");
    let mut plain = String::new();
    let mut quoted = false;
    let mut chars = first.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' => {
                chars.next();
            }
            '[' if !quoted => {
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                }
            }
            '_' | '*' if !quoted => {
                chars.next();
            }
            c if !quoted => plain.push(c),
            _ => {}
        }
    }
    let lower = plain.to_ascii_lowercase();
    if lower == "general" || lower.is_empty() {
        return NumFormat::General;
    }
    let decimals = plain.split_once('.').map_or(0, |(_, rest)| rest.chars().take_while(|c| *c == '0').count() as u8);
    if lower.contains('y') || lower.contains('d') || lower.contains('h') || (lower.contains('m') && !lower.contains('0')) {
        return NumFormat::DateTime { code: first.replace('\\', "").replace('"', "") };
    }
    if plain.contains('%') {
        return NumFormat::Percent { decimals };
    }
    if plain.contains('E') || plain.contains('e') {
        return NumFormat::Scientific { decimals };
    }
    let symbol: String = first.chars().filter(|c| matches!(c, '$' | '\u{a3}' | '\u{20ac}' | '\u{a5}')).take(1).collect();
    if !symbol.is_empty() {
        return NumFormat::Currency { symbol, decimals };
    }
    if plain.contains('0') || plain.contains('#') {
        return NumFormat::Fixed { decimals, grouping: plain.contains(',') };
    }
    NumFormat::General
}

fn builtin_format(id: u16) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 | 6 => "$#,##0",
        7 | 8 => "$#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        37 | 38 => "#,##0",
        39 | 40 => "#,##0.00",
        45 => "mm:ss",
        46 => "h:mm:ss",
        47 => "mm:ss.0",
        48 => "0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// Reads the workbook stream into sheets.
pub fn read(stream: &[u8]) -> Option<Workbook> {
    // Split into records.
    let mut records: Vec<(u16, &[u8], usize)> = Vec::new();
    let mut at = 0;
    while at + 4 <= stream.len() {
        let kind = u16_at(stream, at)?;
        let len = u16_at(stream, at + 2)? as usize;
        let body = stream.get(at + 4..at + 4 + len)?;
        records.push((kind, body, at));
        at += 4 + len;
    }
    if records.first().map(|r| r.0) != Some(0x0809) {
        return None;
    }

    let mut sheets_meta: Vec<(usize, String)> = Vec::new();
    let mut strings: Vec<String> = Vec::new();
    let mut formats: HashMap<u16, String> = HashMap::new();
    let mut xf_format: Vec<u16> = Vec::new();
    // Globals: up to the first EOF.
    let mut i = 0;
    while i < records.len() {
        let (kind, body, _) = records[i];
        match kind {
            0x000A => break,
            0x0085 => {
                let offset = u32_at(body, 0)? as usize;
                let hidden_or_other = body.get(5).copied().unwrap_or(0);
                if hidden_or_other == 0 {
                    sheets_meta.push((offset, plain_string(body, 6, true).unwrap_or_default()));
                }
            }
            0x041E => {
                if let (Some(id), Some(code)) = (u16_at(body, 0), plain_string(body, 2, false)) {
                    formats.insert(id, code);
                }
            }
            0x00E0 => xf_format.push(u16_at(body, 2).unwrap_or(0)),
            0x00FC => {
                let mut parts = vec![body];
                while records.get(i + 1).is_some_and(|r| r.0 == 0x003C) {
                    i += 1;
                    parts.push(records[i].1);
                }
                let mut pieces = Pieces { parts: &parts, part: 0, at: 8 };
                let unique = u32_at(body, 4)? as usize;
                for _ in 0..unique.min(1_000_000) {
                    match pieces.rich_string() {
                        Some(s) => strings.push(s),
                        None => break,
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }

    let format_of = |xf: u16| -> NumFormat {
        let id = xf_format.get(xf as usize).copied().unwrap_or(0);
        match formats.get(&id).map(String::as_str).or_else(|| builtin_format(id)) {
            Some(code) => num_format(code),
            None => NumFormat::General,
        }
    };

    let mut book = Workbook::default();
    for (offset, name) in sheets_meta {
        let Some(start) = records.iter().position(|r| r.2 == offset) else { continue };
        let mut sheet = Sheet { name, ..Default::default() };
        let mut pending_string: Option<(u32, u32, u16)> = None;
        let push = |sheet: &mut Sheet, row: u32, col: u32, xf: u16, value: Value| {
            let format = if matches!(value, Value::Number(_)) { format_of(xf) } else { NumFormat::General };
            sheet.cells.push(SheetCell { row, col, value, formula: None, format, bold: false, italic: false, align: None });
        };
        for &(kind, body, _) in &records[start + 1..] {
            let (row, col, xf) = (
                u16_at(body, 0).unwrap_or(0) as u32,
                u16_at(body, 2).unwrap_or(0) as u32,
                u16_at(body, 4).unwrap_or(0),
            );
            match kind {
                0x000A => break,
                0x00FD => {
                    if let Some(s) = u32_at(body, 6).and_then(|i| strings.get(i as usize)) {
                        push(&mut sheet, row, col, xf, Value::Text(s.clone()));
                    }
                }
                0x0204 => {
                    if let Some(s) = plain_string(body, 6, false) {
                        push(&mut sheet, row, col, xf, Value::Text(s));
                    }
                }
                0x0203 => {
                    if let Some(n) = f64_at(body, 6) {
                        push(&mut sheet, row, col, xf, Value::Number(n));
                    }
                }
                0x027E => {
                    if let Some(v) = u32_at(body, 6) {
                        push(&mut sheet, row, col, xf, Value::Number(rk(v)));
                    }
                }
                0x00BD => {
                    let count = (body.len().saturating_sub(6)) / 6;
                    for k in 0..count {
                        let at = 4 + 6 * k;
                        if let (Some(xf), Some(v)) = (u16_at(body, at), u32_at(body, at + 2)) {
                            push(&mut sheet, row, col + k as u32, xf, Value::Number(rk(v)));
                        }
                    }
                }
                0x0205 => {
                    if body.get(7) == Some(&0) {
                        push(&mut sheet, row, col, xf, Value::Bool(body.get(6) == Some(&1)));
                    }
                }
                0x0006 => {
                    let Some(raw) = body.get(6..14) else { continue };
                    if raw[6] == 0xFF && raw[7] == 0xFF {
                        match raw[0] {
                            0 => pending_string = Some((row, col, xf)),
                            1 => push(&mut sheet, row, col, xf, Value::Bool(raw[2] != 0)),
                            _ => {}
                        }
                    } else if let Some(n) = f64_at(body, 6) {
                        push(&mut sheet, row, col, xf, Value::Number(n));
                    }
                }
                0x0207 => {
                    if let (Some((r, c, x)), Some(s)) = (pending_string.take(), plain_string(body, 0, false)) {
                        push(&mut sheet, r, c, x, Value::Text(s));
                    }
                }
                0x007D => {
                    let (first, last, width) = (
                        u16_at(body, 0).unwrap_or(0) as usize,
                        u16_at(body, 2).unwrap_or(0) as usize,
                        u16_at(body, 4).unwrap_or(0) as f32,
                    );
                    let last = last.min(255);
                    if sheet.columns.len() <= last {
                        sheet.columns.resize(last + 1, 48.0);
                    }
                    for c in first..=last {
                        // 1/256 of a character; a character is about 5.25 pt.
                        sheet.columns[c] = (width / 256.0 * 5.25).max(6.0);
                    }
                }
                _ => {}
            }
        }
        sheet.cells.retain(|c| !matches!(&c.value, Value::Text(t) if t.is_empty()));
        sheet.cells.sort_by_key(|c| (c.row, c.col));
        sheet.cells.dedup_by_key(|c| (c.row, c.col));
        book.sheets.push(sheet);
    }
    if book.sheets.is_empty() {
        return None;
    }
    Some(book)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rk_numbers_decode() {
        assert_eq!(rk((1234 << 2) | 2), 1234.0);
        assert_eq!(rk((1234 << 2) | 3), 12.34);
        assert_eq!(rk((1.5f64.to_bits() >> 32) as u32), 1.5);
    }

    #[test]
    fn format_codes_become_number_formats() {
        assert_eq!(num_format("General"), NumFormat::General);
        assert_eq!(num_format("#,##0.00_);(#,##0.00)"), NumFormat::Fixed { decimals: 2, grouping: true });
        assert_eq!(num_format("0.0%"), NumFormat::Percent { decimals: 1 });
        assert_eq!(num_format("$#,##0.0_);($#,##0.0\\)"), NumFormat::Currency { symbol: "$".into(), decimals: 1 });
        assert_eq!(num_format("d\\-mmm\\-yy"), NumFormat::DateTime { code: "d-mmm-yy".into() });
        assert_eq!(num_format("0.00E+00"), NumFormat::Scientific { decimals: 2 });
    }

    #[test]
    fn strings_continue_across_records() {
        // "abc" split after "a": the continuation restarts with a flag byte
        // saying the rest is two bytes a character.
        let first: &[u8] = &[3, 0, 0, b'a'];
        let second: &[u8] = &[1, b'b', 0, b'c', 0];
        let parts = [first, second];
        let mut p = Pieces { parts: &parts, part: 0, at: 0 };
        assert_eq!(p.rich_string().as_deref(), Some("abc"));
    }

    #[test]
    fn reads_the_works_sample() {
        let data = std::fs::read(format!("{}/tests/samples/testWORKSSpreadsheet7.0.xlr", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let stream = crate::engine::ole_stream(&data, "Workbook").unwrap();
        let book = read(&stream).unwrap();
        assert!(!book.sheets.is_empty());
        assert!(book.sheets.iter().any(|s| !s.cells.is_empty()));
    }
}
