//! RTF 1.x with fonts, colours, paragraph layout, tables, footnotes and a
//! header and footer. Non-ASCII text is written as \uN escapes.

use crate::model::{Align, Block, Para, Run, Style, TextDoc};

struct Tables {
    fonts: Vec<String>,
    colors: Vec<[u8; 3]>,
}

impl Tables {
    fn font(&mut self, name: &str) -> usize {
        if let Some(i) = self.fonts.iter().position(|f| f == name) {
            return i;
        }
        self.fonts.push(name.to_owned());
        self.fonts.len() - 1
    }

    /// Index in the colour table; 0 is "auto".
    fn color(&mut self, c: [u8; 3]) -> usize {
        if let Some(i) = self.colors.iter().position(|x| *x == c) {
            return i + 1;
        }
        self.colors.push(c);
        self.colors.len()
    }
}

fn twips(inches: f32) -> i32 {
    (inches * 1440.0).round() as i32
}

pub fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\line "),
            '\t' => out.push_str("\\tab "),
            c if (c as u32) < 0x20 => {}
            c if c.is_ascii() => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{}?", *unit as i16));
                }
            }
        }
    }
    out
}

fn run_props(t: &mut Tables, s: &Style) -> String {
    let mut p = String::from("\\plain");
    if let Some(f) = &s.font {
        p += &format!("\\f{}", t.font(f));
    }
    p += &format!("\\fs{}", (s.size.unwrap_or(12.0) * 2.0).round() as i32);
    if s.bold {
        p += "\\b";
    }
    if s.italic {
        p += "\\i";
    }
    if s.underline {
        p += "\\ul";
    }
    if s.strike {
        p += "\\strike";
    }
    if s.superscript {
        p += "\\super";
    }
    if s.subscript {
        p += "\\sub";
    }
    if let Some(c) = s.color {
        p += &format!("\\cf{}", t.color(c));
    }
    if let Some(c) = s.highlight {
        p += &format!("\\cb{}", t.color(c));
    }
    p + " "
}

struct Writer<'a> {
    doc: &'a TextDoc,
    t: Tables,
}

impl Writer<'_> {
    fn runs(&mut self, out: &mut String, runs: &[Run]) {
        for run in runs {
            match run {
                Run::Text(text, s) => {
                    let props = run_props(&mut self.t, s);
                    out.push_str(&format!("{{{props}{}}}", escape(text)));
                }
                Run::Tab => out.push_str("\\tab "),
                Run::LineBreak => out.push_str("\\line "),
                Run::PageNumber => out.push_str("{\\field{\\*\\fldinst PAGE}{\\fldrslt 1}}"),
                Run::NoteRef(i) => {
                    let Some(note) = self.doc.notes.get(*i) else { continue };
                    let endnote = if note.kind == crate::model::NoteKind::Endnote { "\\ftnalt" } else { "" };
                    out.push_str(&format!("{{\\super\\chftn}}{{\\footnote{endnote}\\pard\\plain\\fs20 {{\\super\\chftn}} "));
                    let blocks = note.blocks.clone();
                    let mut inner = String::new();
                    self.blocks(&mut inner, &blocks, true);
                    // Paragraph marks inside a footnote separate its paragraphs.
                    out.push_str(inner.trim_end_matches("\\par\n"));
                    out.push('}');
                }
            }
        }
    }

    fn para(&mut self, out: &mut String, p: &Para, in_table: bool) {
        out.push_str("\\pard");
        if in_table {
            out.push_str("\\intbl");
        }
        out.push_str(match p.align {
            Align::Left => "\\ql",
            Align::Center => "\\qc",
            Align::Right => "\\qr",
            Align::Justify => "\\qj",
        });
        if let Some(level) = p.heading {
            out.push_str(&format!("\\outlinelevel{}", level - 1));
        }
        let (mut li, mut fi) = (twips(p.indent), twips(p.first_line));
        if let Some(item) = &p.list {
            li += 360 * item.level as i32;
            fi = -360;
        }
        out.push_str(&format!("\\li{li}\\fi{fi}"));
        out.push_str(&format!("\\sb{}\\sa{}", (p.space_before * 20.0) as i32, (p.space_after * 20.0) as i32));
        if (p.line_spacing - 1.0).abs() > 0.05 {
            out.push_str(&format!("\\sl{}\\slmult1", (p.line_spacing * 240.0) as i32));
        }
        if p.page_break_before {
            out.push_str("\\pagebb");
        }
        out.push(' ');
        if let Some(item) = &p.list {
            out.push_str(&format!("{}\\tab ", escape(&item.label)));
        }
        let runs = p.runs.clone();
        self.runs(out, &runs);
        if !in_table {
            out.push_str("\\par\n");
        }
    }

    fn blocks(&mut self, out: &mut String, blocks: &[Block], _in_note: bool) {
        for block in blocks {
            match block {
                Block::Para(p) => self.para(out, p, false),
                Block::Table(table) => {
                    let n = table.column_count();
                    let width = self.doc.page.text_width();
                    let cols: Vec<f32> = if table.columns.len() >= n {
                        let total: f32 = table.columns.iter().take(n).sum();
                        let scale = if total > width { width / total } else { 1.0 };
                        table.columns.iter().take(n).map(|w| w * scale).collect()
                    } else {
                        vec![width / n as f32; n]
                    };
                    for row in &table.rows {
                        out.push_str("\\trowd\\trgaph108");
                        let mut x = 0.0;
                        let mut col = 0usize;
                        for cell in row {
                            let span = cell.col_span.max(1) as usize;
                            for _ in 0..span {
                                x += cols.get(col).copied().unwrap_or(1.0);
                                col += 1;
                            }
                            out.push_str("\\clbrdrt\\brdrs\\brdrw10\\clbrdrl\\brdrs\\brdrw10\\clbrdrb\\brdrs\\brdrw10\\clbrdrr\\brdrs\\brdrw10");
                            out.push_str(&format!("\\cellx{}", twips(x)));
                        }
                        out.push('\n');
                        for cell in row {
                            let paras: Vec<&Para> = cell
                                .blocks
                                .iter()
                                .filter_map(|b| if let Block::Para(p) = b { Some(p) } else { None })
                                .collect();
                            if paras.is_empty() {
                                out.push_str("\\pard\\intbl ");
                            }
                            for (i, p) in paras.iter().enumerate() {
                                if i > 0 {
                                    out.push_str("\\par ");
                                }
                                self.para(out, p, true);
                            }
                            out.push_str("\\cell\n");
                        }
                        out.push_str("\\row\n");
                    }
                    out.push_str("\\pard\n");
                }
            }
        }
    }
}

pub fn write(doc: &TextDoc) -> String {
    let mut w = Writer {
        doc,
        t: Tables { fonts: vec!["Times New Roman".into()], colors: Vec::new() },
    };
    let mut body = String::new();
    if !doc.header.is_empty() {
        body.push_str("{\\header ");
        w.blocks(&mut body, &doc.header, false);
        body.push_str("}\n");
    }
    if !doc.footer.is_empty() {
        body.push_str("{\\footer ");
        w.blocks(&mut body, &doc.footer, false);
        body.push_str("}\n");
    }
    w.blocks(&mut body, &doc.body, false);

    let mut out = String::from("{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl");
    for (i, f) in w.t.fonts.iter().enumerate() {
        out.push_str(&format!("{{\\f{i}\\fnil {};}}", escape(f)));
    }
    out.push_str("}\n{\\colortbl;");
    for [r, g, b] in &w.t.colors {
        out.push_str(&format!("\\red{r}\\green{g}\\blue{b};"));
    }
    out.push_str("}\n");
    let mut info = String::new();
    if let Some(t) = &doc.meta.title {
        info += &format!("{{\\title {}}}", escape(t));
    }
    if let Some(a) = &doc.meta.author {
        info += &format!("{{\\author {}}}", escape(a));
    }
    if !info.is_empty() {
        out.push_str(&format!("{{\\info{info}}}\n"));
    }
    let p = &doc.page;
    out.push_str(&format!(
        "\\paperw{}\\paperh{}\\margl{}\\margr{}\\margt{}\\margb{}\\fet2\n",
        twips(p.width),
        twips(p.height),
        twips(p.left),
        twips(p.right),
        twips(p.top),
        twips(p.bottom)
    ));
    out.push_str(&body);
    out.push('}');
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn escapes_unicode_and_writes_structure() {
        assert_eq!(super::escape("a{b}\\é東😀"), "a\\{b\\}\\\\\\u233?\\u26481?\\u-10179?\\u-8704?");
        let rtf = super::write(&super::super::tests::sample_doc());
        assert!(rtf.starts_with("{\\rtf1"));
        assert!(rtf.ends_with('}'));
        let opens = rtf.matches('{').count() - rtf.matches("\\{").count();
        let closes = rtf.matches('}').count() - rtf.matches("\\}").count();
        assert_eq!(opens, closes, "braces balance");
        assert!(rtf.contains("{\\footnote"));
        assert!(rtf.contains("\\cellx"));
        assert!(rtf.contains("\\pagebb"));
        assert!(rtf.contains("{\\header "));
        assert!(rtf.contains("\\f1\\fs32\\b Quarterly <report> & notes"));
    }
}
