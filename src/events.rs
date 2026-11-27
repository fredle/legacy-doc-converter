//! Turns the bridge's event stream (one JSON array per librevenge
//! callback) into a `model::Document`.

use serde_json::{Map, Value as Json};

use crate::model::*;

type Props = Map<String, Json>;

/// Builds the document from the event stream of a text or a spreadsheet.
pub fn build(stream: &str, spreadsheet: bool) -> Document {
    if spreadsheet {
        let mut b = SheetBuilder::default();
        for (name, props, text) in parse_lines(stream) {
            b.event(&name, &props, text.as_deref());
        }
        Document::Sheets(b.finish())
    } else {
        let mut b = TextBuilder::new();
        for (name, props, text) in parse_lines(stream) {
            b.event(&name, &props, text.as_deref());
        }
        Document::Text(b.finish())
    }
}

fn parse_lines(stream: &str) -> impl Iterator<Item = (String, Props, Option<String>)> + '_ {
    stream.lines().filter_map(|line| {
        let Ok(Json::Array(mut parts)) = serde_json::from_str::<Json>(line) else {
            return None;
        };
        let name = parts.first()?.as_str()?.to_owned();
        let second = if parts.len() > 1 { parts.swap_remove(1) } else { Json::Null };
        Some(match second {
            Json::Object(props) => (name, props, None),
            Json::String(text) => (name, Props::new(), Some(text)),
            _ => (name, Props::new(), None),
        })
    })
}

fn get<'a>(props: &'a Props, key: &str) -> Option<&'a str> {
    props.get(key).and_then(Json::as_str)
}

fn list<'a>(props: &'a Props, key: &str) -> &'a [Json] {
    props.get(key).and_then(Json::as_array).map_or(&[], Vec::as_slice)
}

/// A length such as "0.5in", "12pt", "2.54cm", "1440*" (twips), in inches.
pub fn inches(s: &str) -> Option<f32> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: f32 = num.parse().ok()?;
    Some(match unit {
        "in" | "" => n,
        "pt" => n / 72.0,
        "cm" => n / 2.54,
        "mm" => n / 25.4,
        "*" => n / 1440.0,
        "px" => n / 96.0,
        _ => return None,
    })
}

fn points(s: &str) -> Option<f32> {
    inches(s).map(|i| i * 72.0)
}

fn number(s: &str) -> Option<f64> {
    s.trim().trim_end_matches('%').parse().ok()
}

fn color(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn truthy(props: &Props, key: &str) -> bool {
    get(props, key) == Some("true")
}

/// Character formatting from a span's (or a cell's) properties.
pub fn style_from(props: &Props) -> Style {
    let underline = |key: &str| get(props, key).is_some_and(|v| v != "none" && !v.is_empty());
    let position = get(props, "style:text-position").unwrap_or("");
    Style {
        font: get(props, "style:font-name").filter(|f| !f.is_empty()).map(str::to_owned),
        size: get(props, "fo:font-size").and_then(points).filter(|s| *s > 1.0),
        bold: get(props, "fo:font-weight").is_some_and(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600)),
        italic: get(props, "fo:font-style").is_some_and(|s| s == "italic" || s == "oblique"),
        underline: underline("style:text-underline-type") || underline("style:text-underline-style"),
        strike: underline("style:text-line-through-type") || underline("style:text-line-through-style"),
        superscript: position.starts_with("super") || position.split(' ').next().and_then(number).is_some_and(|n| n > 0.0),
        subscript: position.starts_with("sub") || position.split(' ').next().and_then(number).is_some_and(|n| n < 0.0),
        color: get(props, "fo:color").and_then(color).filter(|c| *c != [0, 0, 0]),
        highlight: get(props, "fo:background-color")
            .and_then(color)
            .filter(|c| *c != [255, 255, 255]),
    }
}

fn align_from(props: &Props) -> Option<Align> {
    Some(match get(props, "fo:text-align")? {
        "center" => Align::Center,
        "end" | "right" => Align::Right,
        "justify" => Align::Justify,
        _ => Align::Left,
    })
}

// ------------------------------------------------------------------ text

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Body,
    Header,
    Footer,
    Note(usize),
    Cell,
    /// Comments and similar that do not appear in the output.
    Hidden,
}

struct Frame {
    place: Place,
    blocks: Vec<Block>,
    para: Option<Para>,
    span: Style,
}

impl Frame {
    fn new(place: Place) -> Self {
        Self { place, blocks: Vec::new(), para: None, span: Style::default() }
    }
}

struct TableBuild {
    table: Table,
    /// The frame depth the table belongs to.
    depth: usize,
}

struct ListLevel {
    ordered: bool,
    format: String,
    prefix: String,
    suffix: String,
    bullet: String,
    next: u32,
}

struct TextBuilder {
    doc: TextDoc,
    frames: Vec<Frame>,
    tables: Vec<TableBuild>,
    lists: Vec<ListLevel>,
    /// Pending cell properties, kept until the cell closes.
    cells: Vec<(u32, u32)>,
    header_done: bool,
    footer_done: bool,
    page_seen: bool,
    break_next: bool,
}

/// "1", "a", "A", "i", "I" numbering of `n`.
pub fn number_label(n: u32, format: &str) -> String {
    fn roman(mut n: u32) -> String {
        const TABLE: [(u32, &str); 13] = [
            (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"),
            (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
        ];
        let mut out = String::new();
        for (v, s) in TABLE {
            while n >= v {
                out.push_str(s);
                n -= v;
            }
        }
        out
    }
    fn letters(n: u32) -> String {
        column_name(n.saturating_sub(1)).to_lowercase()
    }
    match format {
        "a" => letters(n),
        "A" => letters(n).to_uppercase(),
        "i" => roman(n),
        "I" => roman(n).to_uppercase(),
        _ => n.to_string(),
    }
}

impl TextBuilder {
    fn new() -> Self {
        Self {
            doc: TextDoc::default(),
            frames: vec![Frame::new(Place::Body)],
            tables: Vec::new(),
            lists: Vec::new(),
            cells: Vec::new(),
            header_done: false,
            footer_done: false,
            page_seen: false,
            break_next: false,
        }
    }

    fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("body frame")
    }

    fn close_para(&mut self) {
        let frame = self.frame();
        if let Some(para) = frame.para.take() {
            frame.blocks.push(Block::Para(para));
        }
    }

    fn open_para(&mut self, props: &Props, list: Option<ListItem>) {
        self.close_para();
        let mut para = Para {
            align: align_from(props).unwrap_or_default(),
            indent: get(props, "fo:margin-left").and_then(inches).unwrap_or(0.0).max(0.0),
            first_line: get(props, "fo:text-indent").and_then(inches).unwrap_or(0.0),
            space_before: get(props, "fo:margin-top").and_then(points).unwrap_or(0.0).max(0.0),
            space_after: get(props, "fo:margin-bottom").and_then(points).unwrap_or(0.0).max(0.0),
            line_spacing: get(props, "fo:line-height")
                .filter(|v| v.ends_with('%'))
                .and_then(number)
                .map_or(1.0, |p| (p / 100.0) as f32)
                .clamp(0.5, 4.0),
            page_break_before: get(props, "fo:break-before") == Some("page"),
            heading: get(props, "librevenge:outline-level")
                .or_else(|| get(props, "text:outline-level"))
                .and_then(|l| l.parse::<u8>().ok())
                .filter(|l| (1..=6).contains(l)),
            list,
            runs: Vec::new(),
        };
        if self.break_next && self.frame().place == Place::Body && self.tables.is_empty() {
            para.page_break_before = true;
            self.break_next = false;
        }
        self.frame().para = Some(para);
    }

    fn push_run(&mut self, run: Run) {
        let frame = self.frame();
        let para = frame.para.get_or_insert_with(|| Para { line_spacing: 1.0, ..Default::default() });
        // Join adjacent text with the same style, so writers see whole words.
        if let (Run::Text(add, style), Some(Run::Text(last, last_style))) = (&run, para.runs.last_mut())
            && style == last_style
        {
            last.push_str(add);
            return;
        }
        para.runs.push(run);
    }

    fn push_text(&mut self, text: &str) {
        let style = self.frame().span.clone();
        self.push_run(Run::Text(text.to_owned(), style));
    }

    fn open_frame(&mut self, place: Place) {
        self.frames.push(Frame::new(place));
    }

    fn close_frame(&mut self) -> Option<Frame> {
        if self.frames.len() <= 1 {
            return None;
        }
        self.close_para();
        self.frames.pop()
    }

    fn event(&mut self, name: &str, props: &Props, text: Option<&str>) {
        match name {
            "setDocumentMetaData" => {
                let meta = &mut self.doc.meta;
                meta.title = get(props, "dc:title").filter(|s| !s.is_empty()).map(str::to_owned);
                meta.author = get(props, "dc:creator")
                    .or_else(|| get(props, "meta:initial-creator"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                meta.subject = get(props, "dc:subject").filter(|s| !s.is_empty()).map(str::to_owned);
            }
            "openPageSpan" => {
                if !self.page_seen {
                    let page = &mut self.doc.page;
                    let read = |key: &str, default: f32| get(props, key).and_then(inches).unwrap_or(default);
                    page.width = read("fo:page-width", page.width).clamp(2.0, 30.0);
                    page.height = read("fo:page-height", page.height).clamp(2.0, 40.0);
                    page.top = read("fo:margin-top", page.top).clamp(0.0, 4.0);
                    page.bottom = read("fo:margin-bottom", page.bottom).clamp(0.0, 4.0);
                    page.left = read("fo:margin-left", page.left).clamp(0.0, 4.0);
                    page.right = read("fo:margin-right", page.right).clamp(0.0, 4.0);
                    if page.left + page.right > page.width - 1.0 {
                        page.left = 1.0;
                        page.right = 1.0;
                    }
                }
                self.page_seen = true;
            }
            "openHeader" => self.open_frame(if self.header_done { Place::Hidden } else { Place::Header }),
            "openFooter" => self.open_frame(if self.footer_done { Place::Hidden } else { Place::Footer }),
            "closeHeader" | "closeFooter" => {
                if let Some(frame) = self.close_frame() {
                    let has_text = frame.blocks.iter().any(|b| !matches!(b, Block::Para(p) if p.is_empty()));
                    match frame.place {
                        Place::Header if has_text => {
                            self.doc.header = frame.blocks;
                            self.header_done = true;
                        }
                        Place::Footer if has_text => {
                            self.doc.footer = frame.blocks;
                            self.footer_done = true;
                        }
                        _ => {}
                    }
                }
            }
            "openParagraph" => self.open_para(props, None),
            "closeParagraph" | "closeListElement" => self.close_para(),
            "openListElement" => {
                let level = self.lists.len() as u8;
                let item = self.lists.last_mut().map(|l| {
                    let number = l.next;
                    let label = if l.ordered {
                        l.next += 1;
                        format!("{}{}{}", l.prefix, number_label(number, &l.format), l.suffix)
                    } else {
                        l.bullet.clone()
                    };
                    ListItem {
                        ordered: l.ordered,
                        level: level.max(1),
                        label,
                        format: l.format.clone(),
                        prefix: l.prefix.clone(),
                        suffix: l.suffix.clone(),
                        number,
                    }
                });
                self.open_para(props, item);
            }
            "openOrderedListLevel" | "openUnorderedListLevel" => {
                let ordered = name == "openOrderedListLevel";
                let start = get(props, "text:start-value").and_then(|v| v.parse().ok()).unwrap_or(1);
                let bullet = get(props, "text:bullet-char")
                    .filter(|b| !b.trim().is_empty())
                    // Old fonts put bullets in the private use area; show a plain one.
                    .filter(|b| b.chars().all(|c| !('\u{E000}'..='\u{F8FF}').contains(&c)))
                    .unwrap_or("\u{2022}");
                self.lists.push(ListLevel {
                    ordered,
                    format: get(props, "style:num-format").unwrap_or("1").to_owned(),
                    prefix: get(props, "style:num-prefix").unwrap_or("").to_owned(),
                    suffix: get(props, "style:num-suffix").unwrap_or(".").to_owned(),
                    bullet: bullet.to_owned(),
                    next: start,
                });
            }
            "closeOrderedListLevel" | "closeUnorderedListLevel" => {
                self.lists.pop();
            }
            "openSpan" => self.frame().span = style_from(props),
            "closeSpan" => self.frame().span = Style::default(),
            "insertText" => {
                if let Some(t) = text {
                    // Line breaks inside a text run are soft breaks.
                    for (i, piece) in t.split('\n').enumerate() {
                        if i > 0 {
                            self.push_run(Run::LineBreak);
                        }
                        if !piece.is_empty() {
                            self.push_text(piece);
                        }
                    }
                }
            }
            "insertSpace" => self.push_text(" "),
            "insertTab" => self.push_run(Run::Tab),
            "insertLineBreak" => self.push_run(Run::LineBreak),
            "insertField" => match get(props, "librevenge:field-type") {
                Some("text:page-number") => self.push_run(Run::PageNumber),
                Some("text:page-count") => self.push_text("#"),
                _ => {
                    if let Some(t) = get(props, "librevenge:value").or_else(|| get(props, "text:value")) {
                        let t = t.to_owned();
                        self.push_text(&t);
                    }
                }
            },
            "openFootnote" | "openEndnote" => {
                let kind = if name == "openFootnote" { NoteKind::Footnote } else { NoteKind::Endnote };
                let index = self.doc.notes.len();
                self.doc.notes.push(Note { kind, blocks: Vec::new() });
                // The reference sits in the paragraph being written.
                let span = self.frame().span.clone();
                self.push_run(Run::NoteRef(index));
                self.frame().span = span;
                self.open_frame(Place::Note(index));
            }
            "closeFootnote" | "closeEndnote" => {
                if let Some(frame) = self.close_frame()
                    && let Place::Note(i) = frame.place
                {
                    self.doc.notes[i].blocks = frame.blocks;
                }
            }
            "openComment" => self.open_frame(Place::Hidden),
            "closeComment" => {
                self.close_frame();
            }
            // Text boxes and frames: their text joins the flow where they sit.
            "openTextBox" | "closeTextBox" | "openFrame" | "closeFrame" => {}
            "openTable" => {
                self.close_para();
                let columns = list(props, "librevenge:table-columns")
                    .iter()
                    .filter_map(|c| c.as_object())
                    .filter_map(|c| get(c, "style:column-width").and_then(inches))
                    .collect();
                self.tables.push(TableBuild {
                    table: Table { columns, rows: Vec::new() },
                    depth: self.frames.len(),
                });
            }
            "openTableRow" => {
                if let Some(t) = self.tables.last_mut() {
                    t.table.rows.push(Vec::new());
                }
            }
            "openTableCell" => {
                let span = |key| get(props, key).and_then(|v| v.parse().ok()).unwrap_or(1u32).max(1);
                self.cells.push((span("table:number-columns-spanned"), span("table:number-rows-spanned")));
                self.open_frame(Place::Cell);
            }
            "closeTableCell" => {
                let frame = self.close_frame();
                let (col_span, row_span) = self.cells.pop().unwrap_or((1, 1));
                if let (Some(frame), Some(t)) = (frame, self.tables.last_mut())
                    && let Some(row) = t.table.rows.last_mut()
                {
                    row.push(Cell { blocks: frame.blocks, col_span, row_span, covered: false });
                }
            }
            "insertCoveredTableCell" => {
                if let Some(t) = self.tables.last_mut()
                    && let Some(row) = t.table.rows.last_mut()
                {
                    row.push(Cell { blocks: Vec::new(), col_span: 1, row_span: 1, covered: true });
                }
            }
            "closeTable" => {
                if let Some(t) = self.tables.pop() {
                    while self.frames.len() > t.depth {
                        self.close_frame();
                    }
                    self.close_para();
                    if !t.table.rows.is_empty() {
                        self.frame().blocks.push(Block::Table(t.table));
                    }
                }
            }
            "closePageSpan" => {}
            "openSection" => {
                if get(props, "fo:break-before") == Some("page") {
                    self.break_next = true;
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> TextDoc {
        while self.frames.len() > 1 {
            self.close_frame();
        }
        self.close_para();
        let body = std::mem::take(&mut self.frames[0].blocks);
        self.doc.body = body;
        // Drop trailing empty paragraphs.
        while matches!(self.doc.body.last(), Some(Block::Para(p)) if p.is_empty()) {
            self.doc.body.pop();
        }
        self.doc
    }
}

// ---------------------------------------------------------------- sheets

#[derive(Default)]
struct SheetBuilder {
    book: Workbook,
    formats: std::collections::HashMap<String, NumFormat>,
    next_row: u32,
    cell: Option<(SheetCell, String, bool)>,
    paragraphs: u32,
}

/// An Excel format code from a numbering style's list of parts.
fn datetime_code(parts: &[Json]) -> Option<String> {
    let mut code = String::new();
    for part in parts.iter().filter_map(|p| p.as_object()) {
        let long = get(part, "number:style") == Some("long");
        match get(part, "librevenge:value-type")? {
            "year" => code += if long || get(part, "number:style").is_none() { "yyyy" } else { "yy" },
            "month" => {
                code += match (get(part, "number:textual") == Some("true"), long) {
                    (true, true) => "mmmm",
                    (true, false) => "mmm",
                    (false, true) => "mm",
                    (false, false) => "m",
                }
            }
            "day" => code += if long { "dd" } else { "d" },
            "hours" => code += if long { "hh" } else { "h" },
            "minutes" => code += "mm",
            "seconds" => code += "ss",
            "am-pm" => code += "AM/PM",
            "text" => {
                let t = get(part, "librevenge:text").unwrap_or("");
                for c in t.chars() {
                    if c.is_ascii_alphanumeric() {
                        code.push('\\');
                    }
                    code.push(c);
                }
            }
            _ => {}
        }
    }
    (!code.is_empty()).then_some(code)
}

fn numbering(props: &Props) -> NumFormat {
    let decimals = |p: &Props| get(p, "number:decimal-places").and_then(|d| d.parse().ok()).unwrap_or(2u8).min(15);
    let parts = list(props, "librevenge:format");
    let inner = parts.iter().filter_map(|p| p.as_object()).find(|p| {
        matches!(get(p, "librevenge:value-type"), Some("number") | Some("scientific") | Some("percentage"))
    });
    let places = inner.map_or_else(|| decimals(props), decimals);
    match get(props, "librevenge:value-type").unwrap_or("") {
        "percentage" => NumFormat::Percent { decimals: places },
        "scientific" => NumFormat::Scientific { decimals: places },
        "currency" => {
            let symbol = parts
                .iter()
                .filter_map(|p| p.as_object())
                .find_map(|p| get(p, "librevenge:currency"))
                .unwrap_or("$")
                .to_owned();
            NumFormat::Currency { symbol, decimals: places }
        }
        "date" => NumFormat::DateTime { code: datetime_code(parts).unwrap_or_else(|| "yyyy-mm-dd".into()) },
        "time" => NumFormat::DateTime { code: datetime_code(parts).unwrap_or_else(|| "h:mm:ss".into()) },
        "number" | "float" => {
            if props.contains_key("number:decimal-places") || inner.is_some() {
                let grouping = truthy(props, "number:grouping") || inner.is_some_and(|p| truthy(p, "number:grouping"));
                NumFormat::Fixed { decimals: places, grouping }
            } else {
                NumFormat::General
            }
        }
        _ => NumFormat::General,
    }
}

/// Excel's names for the functions the readers report in other spellings.
fn excel_function(name: &str) -> Option<&'static str> {
    const KNOWN: &[&str] = &[
        "ABS", "ACOS", "AND", "ASIN", "ATAN", "ATAN2", "AVERAGE", "CHAR", "CHOOSE", "CODE", "COLUMNS",
        "COS", "COUNT", "COUNTA", "DATE", "DAY", "DDB", "EXACT", "EXP", "FALSE", "FIND", "FV", "HLOOKUP",
        "HOUR", "IF", "INDEX", "INT", "IRR", "ISERROR", "ISNA", "ISNUMBER", "ISTEXT", "LEFT", "LEN",
        "LN", "LOG10", "LOWER", "MATCH", "MAX", "MID", "MIN", "MINUTE", "MOD", "MONTH", "N", "NA",
        "NOT", "NOW", "NPV", "OR", "PI", "PMT", "PROPER", "PV", "RAND", "RATE", "REPLACE", "REPT",
        "RIGHT", "ROUND", "ROWS", "SECOND", "SIN", "SLN", "SQRT", "STDEV", "STDEVP", "SUM",
        "SUMPRODUCT", "SYD", "TAN", "TIME", "TODAY", "TRIM", "TRUE", "UPPER", "VALUE", "VAR", "VARP",
        "VLOOKUP", "YEAR", "COUNTIF", "SUMIF", "ROUNDUP", "ROUNDDOWN", "TEXT", "DATEVALUE",
        "TIMEVALUE", "MEDIAN", "PRODUCT", "POWER", "SIGN", "TRUNC", "ISBLANK", "LOG", "NPER", "DSUM",
        "DAVG", "DCOUNT", "DMAX", "DMIN", "DVAR",
    ];
    let upper = name.to_ascii_uppercase();
    let upper = match upper.as_str() {
        "AVG" => "AVERAGE".to_owned(),
        "STD" => "STDEVP".to_owned(),
        "VAR" => "VARP".to_owned(),
        "STRING" => "TEXT".to_owned(),
        "LOG" => "LOG10".to_owned(),
        _ => upper,
    };
    KNOWN.iter().copied().find(|k| *k == upper)
}

fn cell_ref(p: &Props, prefix: &str) -> Option<String> {
    let key = |k: &str| format!("librevenge:{prefix}{k}");
    let col: u32 = get(p, &key("column"))?.parse().ok()?;
    let row: u32 = get(p, &key("row"))?.parse().ok()?;
    let abs = |k: &str| if truthy(p, &key(k)) { "$" } else { "" };
    Some(format!("{}{}{}{}", abs("column-absolute"), column_name(col), abs("row-absolute"), row + 1))
}

fn sheet_prefix(name: Option<&str>, current: &str) -> String {
    match name {
        Some(n) if !n.is_empty() && n != current => format!("'{}'!", n.replace('\'', "''")),
        _ => String::new(),
    }
}

/// An Excel formula from librevenge's token list, or None when a token has
/// no safe Excel equivalent (unknown function, another file).
pub fn formula_text(tokens: &[Json], current_sheet: &str) -> Option<String> {
    let mut out = String::new();
    for token in tokens {
        let t = token.as_object()?;
        if t.contains_key("librevenge:file-name") {
            return None;
        }
        match get(t, "librevenge:type")? {
            "librevenge-operator" => {
                let op = get(t, "librevenge:operator")?;
                out += match op {
                    ";" => ",",
                    "#AND#" => return None,
                    other => other,
                };
            }
            "librevenge-function" => out += excel_function(get(t, "librevenge:function")?)?,
            "librevenge-number" => {
                let n: f64 = get(t, "librevenge:number")?.parse().ok()?;
                out += &crate::model::format_number(n, &NumFormat::General);
            }
            "librevenge-text" => {
                out.push('"');
                out += &get(t, "librevenge:text").unwrap_or("").replace('"', "\"\"");
                out.push('"');
            }
            "librevenge-cell" => {
                out += &sheet_prefix(get(t, "librevenge:sheet-name"), current_sheet);
                out += &cell_ref(t, "")?;
            }
            "librevenge-cells" => {
                out += &sheet_prefix(get(t, "librevenge:sheet-name"), current_sheet);
                out += &cell_ref(t, "start-")?;
                out.push(':');
                out += &cell_ref(t, "end-")?;
            }
            _ => return None,
        }
    }
    // Lotus formulas start with "+" or "@" conventions; an empty one is no use.
    let trimmed = out.trim_start_matches('+').to_owned();
    (!trimmed.is_empty() && trimmed.chars().filter(|&c| c == '(').count() == trimmed.chars().filter(|&c| c == ')').count())
        .then_some(trimmed)
}

impl SheetBuilder {
    fn sheet(&mut self) -> &mut Sheet {
        if self.book.sheets.is_empty() {
            self.book.sheets.push(Sheet { name: "Sheet1".into(), ..Default::default() });
        }
        self.book.sheets.last_mut().expect("a sheet")
    }

    fn event(&mut self, name: &str, props: &Props, text: Option<&str>) {
        match name {
            "setDocumentMetaData" => {
                self.book.meta.title = get(props, "dc:title").filter(|s| !s.is_empty()).map(str::to_owned);
                self.book.meta.author = get(props, "dc:creator").filter(|s| !s.is_empty()).map(str::to_owned);
            }
            "defineSheetNumberingStyle" => {
                if let Some(n) = get(props, "librevenge:name") {
                    self.formats.insert(n.to_owned(), numbering(props));
                }
            }
            "openSheet" => {
                let index = self.book.sheets.len() + 1;
                let name = get(props, "librevenge:sheet-name")
                    .filter(|n| !n.trim().is_empty())
                    .map_or_else(|| format!("Sheet{index}"), str::to_owned);
                let mut columns = Vec::new();
                for col in list(props, "librevenge:columns").iter().filter_map(|c| c.as_object()) {
                    let width = get(col, "style:column-width").and_then(points).unwrap_or(64.0);
                    let repeat: usize = get(col, "table:number-columns-repeated")
                        .and_then(|r| r.parse().ok())
                        .unwrap_or(1usize)
                        .min(16_384usize.saturating_sub(columns.len()));
                    columns.extend(std::iter::repeat_n(width, repeat));
                }
                self.book.sheets.push(Sheet { name, columns, ..Default::default() });
                self.next_row = 0;
            }
            "openSheetRow" => {
                let repeat: u32 = get(props, "table:number-rows-repeated").and_then(|r| r.parse().ok()).unwrap_or(1);
                let row = self.next_row;
                if let Some(h) = get(props, "style:row-height").and_then(points)
                    && repeat < 1000
                {
                    let sheet = self.sheet();
                    for r in row..row + repeat.max(1) {
                        sheet.row_heights.push((r, h));
                    }
                }
                self.next_row = row.saturating_add(repeat.max(1));
            }
            "openSheetCell" => {
                let row = get(props, "librevenge:row")
                    .and_then(|r| r.parse().ok())
                    .unwrap_or(self.next_row.saturating_sub(1));
                let col = get(props, "librevenge:column").and_then(|c| c.parse().ok()).unwrap_or(0);
                let style = style_from(props);
                let mut format = get(props, "librevenge:numbering-name")
                    .and_then(|n| self.formats.get(n).cloned())
                    .unwrap_or_default();
                let value_type = get(props, "librevenge:value-type").unwrap_or("");
                let raw = get(props, "librevenge:value").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
                let value = match value_type {
                    "float" | "number" | "percentage" | "currency" | "scientific" => {
                        if format == NumFormat::General {
                            format = match value_type {
                                "percentage" => NumFormat::Percent { decimals: 0 },
                                "currency" => NumFormat::Currency { symbol: "$".into(), decimals: 2 },
                                "scientific" => NumFormat::Scientific { decimals: 2 },
                                _ => NumFormat::General,
                            };
                        }
                        raw.map_or(Value::Empty, Value::Number)
                    }
                    "boolean" => raw.map_or(Value::Empty, |v| Value::Bool(v != 0.0)),
                    "date" | "time" => {
                        let field = |k: &str| get(props, k).and_then(|v| v.parse::<f64>().ok());
                        let date = match (field("librevenge:year"), field("librevenge:month"), field("librevenge:day")) {
                            (Some(y), Some(m), Some(d)) if (1..=12).contains(&(m as u32)) => {
                                Some(date_serial(y as i32, m as u32, (d as u32).clamp(1, 31)))
                            }
                            _ => None,
                        };
                        let time = match (field("librevenge:hours"), field("librevenge:minutes")) {
                            (Some(h), Some(m)) => {
                                Some((h * 3600.0 + m * 60.0 + field("librevenge:seconds").unwrap_or(0.0)) / 86_400.0)
                            }
                            _ => None,
                        };
                        if !matches!(format, NumFormat::DateTime { .. }) {
                            format = NumFormat::DateTime {
                                code: match (date.is_some(), time.is_some()) {
                                    (true, true) => "yyyy-mm-dd hh:mm",
                                    (false, true) => "h:mm:ss",
                                    _ => "yyyy-mm-dd",
                                }
                                .into(),
                            };
                        }
                        match (date, time) {
                            (None, None) => raw.map_or(Value::Empty, Value::Number),
                            (d, t) => Value::Number(d.unwrap_or(0.0) + t.unwrap_or(0.0)),
                        }
                    }
                    _ => Value::Empty,
                };
                let current = self.sheet().name.clone();
                let formula = formula_text(list(props, "librevenge:formula"), &current);
                let cell = SheetCell {
                    row,
                    col,
                    value,
                    formula,
                    format,
                    bold: style.bold,
                    italic: style.italic,
                    align: align_from(props),
                };
                self.cell = Some((cell, String::new(), false));
                self.paragraphs = 0;
            }
            "openParagraph" => {
                if let Some((_, text, _)) = &mut self.cell {
                    if self.paragraphs > 0 {
                        text.push('\n');
                    }
                    self.paragraphs += 1;
                }
            }
            "openSpan" => {
                if let Some((cell, _, _)) = &mut self.cell {
                    let s = style_from(props);
                    cell.bold |= s.bold;
                    cell.italic |= s.italic;
                }
            }
            "insertText" | "insertSpace" | "insertTab" => {
                if let Some((_, buf, any)) = &mut self.cell {
                    buf.push_str(match name {
                        "insertSpace" => " ",
                        "insertTab" => "\t",
                        _ => text.unwrap_or(""),
                    });
                    *any = true;
                }
            }
            "insertLineBreak" => {
                if let Some((_, buf, _)) = &mut self.cell {
                    buf.push('\n');
                }
            }
            "closeSheetCell" => {
                if let Some((mut cell, text, any)) = self.cell.take() {
                    if cell.value == Value::Empty && any {
                        let trimmed = text.trim_end_matches('\n');
                        if !trimmed.trim().is_empty() {
                            cell.value = Value::Text(trimmed.to_owned());
                        }
                    }
                    if cell.value != Value::Empty || cell.formula.is_some() {
                        self.sheet().cells.push(cell);
                    }
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Workbook {
        for sheet in &mut self.book.sheets {
            sheet.cells.sort_by_key(|c| (c.row, c.col));
            sheet.cells.dedup_by_key(|c| (c.row, c.col));
            // Keep only row heights that differ from the sheet's usual one.
            sheet.row_heights.sort_by_key(|r| r.0);
            sheet.row_heights.dedup_by_key(|r| r.0);
        }
        // A database or chart-only file may yield empty sheets; keep at least one.
        if self.book.sheets.is_empty() {
            self.book.sheets.push(Sheet { name: "Sheet1".into(), ..Default::default() });
        }
        self.book
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_convert_to_inches() {
        assert_eq!(inches("0.5in"), Some(0.5));
        assert_eq!(inches("72pt"), Some(1.0));
        assert_eq!(inches("2.54cm"), Some(1.0));
        assert_eq!(inches("1440*"), Some(1.0));
        assert_eq!(inches("wide"), None);
    }

    #[test]
    fn list_labels_count_in_each_style() {
        assert_eq!(number_label(3, "1"), "3");
        assert_eq!(number_label(2, "a"), "b");
        assert_eq!(number_label(28, "A"), "AB");
        assert_eq!(number_label(14, "i"), "xiv");
        assert_eq!(number_label(1990, "I"), "MCMXC");
    }

    #[test]
    fn text_events_make_paragraphs_runs_tables_and_notes() {
        let stream = r##"["openPageSpan",{"fo:page-width":"8.2675in","fo:margin-left":"1in"}]
["openParagraph",{"fo:text-align":"center","fo:break-before":"page"}]
["openSpan",{"fo:font-weight":"bold","fo:font-size":"14pt","style:font-name":"Courier"}]
["insertText","Title"]
["closeSpan"]
["closeParagraph"]
["openParagraph",{}]
["insertText","See"]
["insertSpace"]
["insertText","this"]
["openFootnote",{}]
["openParagraph",{}]
["insertText","A note."]
["closeParagraph"]
["closeFootnote"]
["insertTab"]
["insertText","end"]
["closeParagraph"]
["openTable",{"librevenge:table-columns":[{"style:column-width":"1in"},{"style:column-width":"2in"}]}]
["openTableRow",{}]
["openTableCell",{"table:number-columns-spanned":"2"}]
["openParagraph",{}]
["insertText","Wide"]
["closeParagraph"]
["closeTableCell"]
["insertCoveredTableCell",{}]
["closeTableRow"]
["closeTable"]
["openOrderedListLevel",{"style:num-format":"a","style:num-suffix":")"}]
["openListElement",{}]
["insertText","first"]
["closeListElement"]
["openListElement",{}]
["insertText","second"]
["closeListElement"]
["closeOrderedListLevel"]
"##;
        let Document::Text(doc) = build(stream, false) else { panic!() };
        assert!((doc.page.width - 8.2675).abs() < 1e-4);
        assert_eq!(doc.body.len(), 5);
        let Block::Para(title) = &doc.body[0] else { panic!() };
        assert_eq!(title.align, Align::Center);
        assert!(title.page_break_before);
        let Run::Text(t, s) = &title.runs[0] else { panic!() };
        assert_eq!((t.as_str(), s.bold, s.size, s.font.as_deref()), ("Title", true, Some(14.0), Some("Courier")));
        let Block::Para(p) = &doc.body[1] else { panic!() };
        assert_eq!(p.runs[0], Run::Text("See this".into(), Style::default()));
        assert_eq!(p.runs[1], Run::NoteRef(0));
        assert_eq!(p.runs[2], Run::Tab);
        assert_eq!(doc.notes.len(), 1);
        let Block::Table(table) = &doc.body[2] else { panic!() };
        assert_eq!(table.columns, vec![1.0, 2.0]);
        assert_eq!(table.rows[0][0].col_span, 2);
        assert!(table.rows[0][1].covered);
        let Block::Para(second) = &doc.body[4] else { panic!() };
        assert_eq!(second.list.as_ref().unwrap().label, "b)");
    }

    #[test]
    fn sheet_events_make_typed_cells_formulas_and_formats() {
        let stream = r##"["defineSheetNumberingStyle",{"librevenge:name":"N0","librevenge:value-type":"currency","librevenge:format":[{"librevenge:currency":"£","librevenge:value-type":"currency-symbol"},{"librevenge:value-type":"number","number:decimal-places":"2"}]}]
["defineSheetNumberingStyle",{"librevenge:name":"D0","librevenge:value-type":"date","librevenge:format":[{"librevenge:value-type":"day"},{"librevenge:text":"-","librevenge:value-type":"text"},{"librevenge:value-type":"month","number:textual":"true"},{"librevenge:text":"-","librevenge:value-type":"text"},{"librevenge:value-type":"year"}]}]
["openSheet",{"librevenge:sheet-name":"Budget","librevenge:columns":[{"style:column-width":"72pt","table:number-columns-repeated":"3"}]}]
["openSheetRow",{}]
["openSheetCell",{"librevenge:row":"0","librevenge:column":"0"}]
["openParagraph",{}]
["insertText","Rent"]
["closeParagraph"]
["closeSheetCell"]
["openSheetCell",{"librevenge:row":"0","librevenge:column":"1","librevenge:value-type":"currency","librevenge:value":"450.5","librevenge:numbering-name":"N0"}]
["closeSheetCell"]
["openSheetCell",{"librevenge:row":"0","librevenge:column":"2","librevenge:value-type":"float","librevenge:value":"901","librevenge:formula":[{"librevenge:type":"librevenge-function","librevenge:function":"Sum"},{"librevenge:type":"librevenge-operator","librevenge:operator":"("},{"librevenge:type":"librevenge-cells","librevenge:start-column":"1","librevenge:start-row":"0","librevenge:end-column":"1","librevenge:end-row":"1","librevenge:end-column-absolute":"true"},{"librevenge:type":"librevenge-operator","librevenge:operator":")"}]}]
["closeSheetCell"]
["closeSheetRow"]
["openSheetRow",{}]
["openSheetCell",{"librevenge:row":"1","librevenge:column":"0","librevenge:value-type":"date","librevenge:year":"1994","librevenge:month":"3","librevenge:day":"7","librevenge:numbering-name":"D0"}]
["closeSheetCell"]
["closeSheetRow"]
["closeSheet"]
"##;
        let Document::Sheets(book) = build(stream, true) else { panic!() };
        let sheet = &book.sheets[0];
        assert_eq!(sheet.name, "Budget");
        assert_eq!(sheet.columns, vec![72.0; 3]);
        assert_eq!(sheet.cells.len(), 4);
        assert_eq!(sheet.cells[0].value, Value::Text("Rent".into()));
        assert_eq!(sheet.cells[1].display(), "£450.50");
        assert_eq!(sheet.cells[2].formula.as_deref(), Some("SUM(B1:$B2)"));
        assert_eq!(sheet.cells[3].display(), "7-Mar-1994");
    }

    #[test]
    fn unknown_functions_and_other_files_are_not_written_as_formulas() {
        let tokens: Vec<Json> = serde_json::from_str(
            r#"[{"librevenge:type":"librevenge-function","librevenge:function":"Frobnicate"},
                {"librevenge:type":"librevenge-operator","librevenge:operator":"("},
                {"librevenge:type":"librevenge-operator","librevenge:operator":")"}]"#,
        )
        .unwrap();
        assert_eq!(formula_text(&tokens, "S"), None);
        let tokens: Vec<Json> = serde_json::from_str(
            r#"[{"librevenge:type":"librevenge-cell","librevenge:column":"1","librevenge:row":"3","librevenge:file-name":"OTHER"}]"#,
        )
        .unwrap();
        assert_eq!(formula_text(&tokens, "S"), None);
        let tokens: Vec<Json> = serde_json::from_str(
            r#"[{"librevenge:type":"librevenge-cell","librevenge:column":"27","librevenge:row":"3","librevenge:sheet-name":"Other sheet","librevenge:row-absolute":"true"},
                {"librevenge:type":"librevenge-operator","librevenge:operator":"*"},
                {"librevenge:type":"librevenge-number","librevenge:number":"2.5000"}]"#,
        )
        .unwrap();
        assert_eq!(formula_text(&tokens, "S").as_deref(), Some("'Other sheet'!AB$4*2.5"));
    }
}
