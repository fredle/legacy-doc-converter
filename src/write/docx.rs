//! DOCX (Office Open XML word processing), written directly as XML parts in
//! a zip: paragraphs and runs with their formatting, headings, numbered and
//! bulleted lists, tables with merged cells, footnotes and endnotes, page
//! breaks, the page size and margins, and a header and footer.

use super::xml_escape as esc;
use crate::model::{Align, Block, ListItem, NoteKind, Para, Run, Style, Table, TextDoc};

const W_NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
                    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn twips(inches: f32) -> i32 {
    (inches * 1440.0).round() as i32
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

fn num_fmt(format: &str) -> &'static str {
    match format {
        "a" => "lowerLetter",
        "A" => "upperLetter",
        "i" => "lowerRoman",
        "I" => "upperRoman",
        _ => "decimal",
    }
}

/// One numbered or bulleted list: its levels' formats and first numbers.
#[derive(Default)]
struct ListDef {
    levels: [Option<(ListItem, u32)>; 9],
}

struct Writer<'a> {
    doc: &'a TextDoc,
    lists: Vec<ListDef>,
    /// The list the previous paragraph belonged to, to keep numbering going.
    open_list: Option<usize>,
    footnotes: Vec<(usize, String)>,
    endnotes: Vec<(usize, String)>,
}

fn run_props(s: &Style, extra: &str) -> String {
    let mut p = String::new();
    p += extra;
    if let Some(f) = &s.font {
        let f = esc(f);
        p += &format!("<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:eastAsia=\"{f}\"/>");
    }
    if s.bold {
        p += "<w:b/><w:bCs/>";
    }
    if s.italic {
        p += "<w:i/><w:iCs/>";
    }
    if s.strike {
        p += "<w:strike/>";
    }
    if let Some(c) = s.color {
        p += &format!("<w:color w:val=\"{}\"/>", hex(c));
    }
    if let Some(size) = s.size {
        let half = (size * 2.0).round() as i32;
        p += &format!("<w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/>");
    }
    if s.underline {
        p += "<w:u w:val=\"single\"/>";
    }
    if let Some(c) = s.highlight {
        p += &format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c));
    }
    if s.superscript {
        p += "<w:vertAlign w:val=\"superscript\"/>";
    } else if s.subscript {
        p += "<w:vertAlign w:val=\"subscript\"/>";
    }
    if p.is_empty() { p } else { format!("<w:rPr>{p}</w:rPr>") }
}

impl Writer<'_> {
    fn runs(&mut self, out: &mut String, runs: &[Run]) {
        let mut style = Style::default();
        for run in runs {
            match run {
                Run::Text(t, s) => {
                    style = s.clone();
                    out.push_str(&format!(
                        "<w:r>{}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        run_props(s, ""),
                        esc(t)
                    ));
                }
                Run::Tab => out.push_str(&format!("<w:r>{}<w:tab/></w:r>", run_props(&style, ""))),
                Run::LineBreak => out.push_str("<w:r><w:br/></w:r>"),
                Run::PageNumber => out.push_str(&format!(
                    "<w:fldSimple w:instr=\" PAGE \"><w:r>{}<w:t>1</w:t></w:r></w:fldSimple>",
                    run_props(&style, "")
                )),
                Run::NoteRef(i) => {
                    let Some(note) = self.doc.notes.get(*i) else { continue };
                    let (kind, list) = match note.kind {
                        NoteKind::Footnote => ("footnote", &mut self.footnotes),
                        NoteKind::Endnote => ("endnote", &mut self.endnotes),
                    };
                    let id = list.len() + 1;
                    list.push((*i, String::new()));
                    let style = if kind == "footnote" { "FootnoteReference" } else { "EndnoteReference" };
                    out.push_str(&format!(
                        "<w:r><w:rPr><w:rStyle w:val=\"{style}\"/></w:rPr><w:{kind}Reference w:id=\"{id}\"/></w:r>"
                    ));
                }
            }
        }
    }

    fn list_id(&mut self, item: &ListItem) -> usize {
        let level = (item.level.clamp(1, 9) - 1) as usize;
        let id = match self.open_list {
            // Same list unless this level already has a different kind.
            Some(id) if self.lists[id].levels[level].as_ref().is_none_or(|(l, _)| l.ordered == item.ordered && l.format == item.format) => id,
            _ => {
                self.lists.push(ListDef::default());
                self.lists.len() - 1
            }
        };
        let def = &mut self.lists[id];
        if def.levels[level].is_none() {
            def.levels[level] = Some((item.clone(), item.number));
        }
        self.open_list = Some(id);
        id
    }

    fn para(&mut self, out: &mut String, p: &Para, note: Option<NoteKind>) {
        let mut ppr = String::new();
        if let Some(level) = p.heading {
            ppr += &format!("<w:pStyle w:val=\"Heading{level}\"/>");
        } else if let Some(kind) = note {
            ppr += if kind == NoteKind::Footnote { "<w:pStyle w:val=\"FootnoteText\"/>" } else { "<w:pStyle w:val=\"EndnoteText\"/>" };
        }
        if p.page_break_before {
            ppr += "<w:pageBreakBefore/>";
        }
        match &p.list {
            Some(item) if note.is_none() => {
                let id = self.list_id(item);
                ppr += &format!(
                    "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{}\"/></w:numPr>",
                    item.level.clamp(1, 9) - 1,
                    id + 1
                );
            }
            _ => {
                if note.is_none() {
                    self.open_list = None;
                }
            }
        }
        let line = (p.line_spacing * 240.0).round() as i32;
        ppr += &format!(
            "<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"{line}\" w:lineRule=\"auto\"/>",
            (p.space_before * 20.0).round() as i32,
            (p.space_after * 20.0).round() as i32
        );
        if p.list.is_none() && (p.indent != 0.0 || p.first_line != 0.0) {
            let first = if p.first_line >= 0.0 {
                format!("w:firstLine=\"{}\"", twips(p.first_line))
            } else {
                format!("w:hanging=\"{}\"", twips(-p.first_line))
            };
            ppr += &format!("<w:ind w:left=\"{}\" {first}/>", twips(p.indent));
        }
        ppr += match p.align {
            Align::Left => "",
            Align::Center => "<w:jc w:val=\"center\"/>",
            Align::Right => "<w:jc w:val=\"right\"/>",
            Align::Justify => "<w:jc w:val=\"both\"/>",
        };
        out.push_str(&format!("<w:p><w:pPr>{ppr}</w:pPr>"));
        if let Some(kind) = note {
            let (style, mark) = match kind {
                NoteKind::Footnote => ("FootnoteReference", "footnoteRef"),
                NoteKind::Endnote => ("EndnoteReference", "endnoteRef"),
            };
            out.push_str(&format!(
                "<w:r><w:rPr><w:rStyle w:val=\"{style}\"/></w:rPr><w:{mark}/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>"
            ));
        }
        self.runs(out, &p.runs);
        out.push_str("</w:p>");
    }

    fn table(&mut self, out: &mut String, t: &Table, width: f32) {
        self.open_list = None;
        let n = t.column_count();
        let cols: Vec<i32> = if t.columns.len() >= n {
            let total: f32 = t.columns.iter().take(n).sum();
            let scale = if total > width { width / total } else { 1.0 };
            t.columns.iter().take(n).map(|w| twips(w * scale)).collect()
        } else {
            vec![twips(width / n as f32); n]
        };
        out.push_str(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/>\
             <w:tblBorders><w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
             <w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
             <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
             <w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
             <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
             <w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/></w:tblBorders>\
             <w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid>",
        );
        for w in &cols {
            out.push_str(&format!("<w:gridCol w:w=\"{w}\"/>"));
        }
        out.push_str("</w:tblGrid>");
        // For each grid column, the last row a vertical merge covers and
        // how many columns it spans.
        let mut vmerge: Vec<(usize, usize)> = vec![(0, 0); n];
        for (r, row) in t.rows.iter().enumerate() {
            out.push_str("<w:tr>");
            let mut col = 0usize;
            let mut emitted = false;
            for cell in row {
                if col >= n {
                    break;
                }
                if cell.covered {
                    let (until, span) = vmerge[col];
                    if r > 0 && r <= until && span > 0 {
                        let w: i32 = cols[col..(col + span).min(n)].iter().sum();
                        out.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{w}\" w:type=\"dxa\"/>"));
                        if span > 1 {
                            out.push_str(&format!("<w:gridSpan w:val=\"{span}\"/>"));
                        }
                        out.push_str("<w:vMerge/></w:tcPr><w:p/></w:tc>");
                        col += span;
                        emitted = true;
                    }
                    // A cell covered from the left is part of the span before it.
                    continue;
                }
                let span = (cell.col_span.max(1) as usize).min(n - col);
                let w: i32 = cols[col..col + span].iter().sum();
                out.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{w}\" w:type=\"dxa\"/>"));
                if span > 1 {
                    out.push_str(&format!("<w:gridSpan w:val=\"{span}\"/>"));
                }
                if cell.row_span > 1 {
                    out.push_str("<w:vMerge w:val=\"restart\"/>");
                    vmerge[col] = (r + cell.row_span as usize - 1, span);
                }
                out.push_str("</w:tcPr>");
                let inner = w as f32 / 1440.0;
                self.blocks(out, &cell.blocks, inner, None);
                if !matches!(cell.blocks.last(), Some(Block::Para(_))) {
                    out.push_str("<w:p/>");
                }
                out.push_str("</w:tc>");
                col += span;
                emitted = true;
            }
            if !emitted {
                out.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/></w:tcPr><w:p/></w:tc>", cols[0]));
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
    }

    fn blocks(&mut self, out: &mut String, blocks: &[Block], width: f32, note: Option<NoteKind>) {
        for block in blocks {
            match block {
                Block::Para(p) => self.para(out, p, note),
                Block::Table(t) => self.table(out, t, width),
            }
        }
    }

    fn numbering(&self) -> String {
        let mut out = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering {W_NS}>");
        for (i, def) in self.lists.iter().enumerate() {
            out.push_str(&format!("<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"multilevel\"/>"));
            for level in 0..9 {
                let left = 360 * (level + 1);
                let (fmt, text, start) = match &def.levels[level] {
                    Some((item, start)) if !item.ordered => ("bullet".to_owned(), esc(&item.label), 1),
                    Some((item, start)) => (
                        num_fmt(&item.format).to_owned(),
                        format!("{}%{}{}", esc(&item.prefix), level + 1, esc(&item.suffix)),
                        *start,
                    ),
                    None => ("decimal".to_owned(), format!("%{}.", level + 1), 1),
                };
                out.push_str(&format!(
                    "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"{start}\"/><w:numFmt w:val=\"{fmt}\"/>\
                     <w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/>\
                     <w:pPr><w:ind w:left=\"{left}\" w:hanging=\"360\"/></w:pPr></w:lvl>"
                ));
            }
            out.push_str("</w:abstractNum>");
        }
        for i in 0..self.lists.len() {
            out.push_str(&format!("<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{i}\"/></w:num>", i + 1));
        }
        out.push_str("</w:numbering>");
        out
    }

    fn notes(&mut self, kind: NoteKind) -> String {
        let (tag, list) = match kind {
            NoteKind::Footnote => ("footnote", std::mem::take(&mut self.footnotes)),
            NoteKind::Endnote => ("endnote", std::mem::take(&mut self.endnotes)),
        };
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:{tag}s {W_NS}>\
             <w:{tag} w:type=\"separator\" w:id=\"-1\"><w:p><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:r><w:separator/></w:r></w:p></w:{tag}>\
             <w:{tag} w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:{tag}>"
        );
        let width = self.doc.page.text_width();
        for (id, (index, _)) in list.iter().enumerate() {
            out.push_str(&format!("<w:{tag} w:id=\"{}\">", id + 1));
            let blocks = self.doc.notes[*index].blocks.clone();
            let mut body = String::new();
            // The note mark goes in the first paragraph only.
            let mut first = true;
            for block in &blocks {
                match block {
                    Block::Para(p) => {
                        self.para(&mut body, p, if first { Some(kind) } else { None });
                        first = false;
                    }
                    Block::Table(t) => self.table(&mut body, t, width),
                }
            }
            if first {
                self.para(&mut body, &Para { line_spacing: 1.0, ..Default::default() }, Some(kind));
            }
            out.push_str(&body);
            out.push_str(&format!("</w:{tag}>"));
        }
        out.push_str(&format!("</w:{tag}s>"));
        out
    }
}

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:cs="Times New Roman" w:eastAsia="Times New Roman"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="en-US"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="26"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/><w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="20"/></w:rPr></w:style><w:style w:type="character" w:styleId="FootnoteReference"><w:name w:val="footnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="EndnoteText"><w:name w:val="endnote text"/><w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="20"/></w:rPr></w:style><w:style w:type="character" w:styleId="EndnoteReference"><w:name w:val="endnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:semiHidden/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/></w:style></w:styles>"#;

const SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:defaultTabStop w:val="720"/><w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#;

fn core_props(doc: &TextDoc) -> String {
    let mut props = String::new();
    if let Some(t) = &doc.meta.title {
        props += &format!("<dc:title>{}</dc:title>", esc(t));
    }
    if let Some(s) = &doc.meta.subject {
        props += &format!("<dc:subject>{}</dc:subject>", esc(s));
    }
    if let Some(a) = &doc.meta.author {
        props += &format!("<dc:creator>{}</dc:creator>", esc(a));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties \
         xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">{props}</cp:coreProperties>"
    )
}

pub fn write(doc: &TextDoc) -> Result<Vec<u8>, String> {
    let mut w = Writer { doc, lists: Vec::new(), open_list: None, footnotes: Vec::new(), endnotes: Vec::new() };
    let width = doc.page.text_width();

    let mut body = String::new();
    w.blocks(&mut body, &doc.body, width, None);
    if !matches!(doc.body.last(), Some(Block::Para(_))) {
        body.push_str("<w:p/>");
    }
    let mut part = |blocks: &[Block], tag: &str| -> Option<String> {
        if blocks.is_empty() {
            return None;
        }
        let mut s = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:{tag} {W_NS}>");
        w.blocks(&mut s, blocks, width, None);
        if !matches!(blocks.last(), Some(Block::Para(_))) {
            s.push_str("<w:p/>");
        }
        s.push_str(&format!("</w:{tag}>"));
        Some(s)
    };
    let header = part(&doc.header, "hdr");
    let footer = part(&doc.footer, "ftr");
    let footnotes = w.notes(NoteKind::Footnote);
    let endnotes = w.notes(NoteKind::Endnote);
    let numbering = w.numbering();

    let p = &doc.page;
    let mut sect = String::from("<w:sectPr>");
    if header.is_some() {
        sect += "<w:headerReference w:type=\"default\" r:id=\"rIdHeader\"/>";
    }
    if footer.is_some() {
        sect += "<w:footerReference w:type=\"default\" r:id=\"rIdFooter\"/>";
    }
    let header_space = twips((p.top / 2.0).max(0.3));
    sect += &format!(
        "<w:pgSz w:w=\"{}\" w:h=\"{}\"{}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{header_space}\" w:footer=\"{header_space}\" w:gutter=\"0\"/></w:sectPr>",
        twips(p.width),
        twips(p.height),
        if p.width > p.height { " w:orient=\"landscape\"" } else { "" },
        twips(p.top),
        twips(p.right),
        twips(p.bottom),
        twips(p.left)
    );
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document {W_NS}><w:body>{body}{sect}</w:body></w:document>"
    );

    let mut rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rIdStyles\" Type=\"{REL}/styles\" Target=\"styles.xml\"/>\
         <Relationship Id=\"rIdSettings\" Type=\"{REL}/settings\" Target=\"settings.xml\"/>\
         <Relationship Id=\"rIdNumbering\" Type=\"{REL}/numbering\" Target=\"numbering.xml\"/>\
         <Relationship Id=\"rIdFootnotes\" Type=\"{REL}/footnotes\" Target=\"footnotes.xml\"/>\
         <Relationship Id=\"rIdEndnotes\" Type=\"{REL}/endnotes\" Target=\"endnotes.xml\"/>"
    );
    let mut types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
         <Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
         <Override PartName=\"/word/footnotes.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml\"/>\
         <Override PartName=\"/word/endnotes.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml\"/>\
         <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
    );
    let mut files: Vec<(&str, String)> = Vec::new();
    if let Some(h) = header {
        rels += &format!("<Relationship Id=\"rIdHeader\" Type=\"{REL}/header\" Target=\"header1.xml\"/>");
        types += "<Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/>";
        files.push(("word/header1.xml", h));
    }
    if let Some(f) = footer {
        rels += &format!("<Relationship Id=\"rIdFooter\" Type=\"{REL}/footer\" Target=\"footer1.xml\"/>");
        types += "<Override PartName=\"/word/footer1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml\"/>";
        files.push(("word/footer1.xml", f));
    }
    rels += "</Relationships>";
    types += "</Types>";
    let root_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"word/document.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
         </Relationships>"
    );

    let mut all: Vec<(&str, String)> = vec![
        ("[Content_Types].xml", types),
        ("_rels/.rels", root_rels),
        ("docProps/core.xml", core_props(doc)),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", rels),
        ("word/styles.xml", STYLES.to_owned()),
        ("word/settings.xml", SETTINGS.to_owned()),
        ("word/numbering.xml", numbering),
        ("word/footnotes.xml", footnotes),
        ("word/endnotes.xml", endnotes),
    ];
    all.extend(files);
    super::package::pack(&all)
}

#[cfg(test)]
mod tests {
    use super::super::package::tests::{read_zip, well_formed};

    #[test]
    fn writes_a_well_formed_package() {
        let bytes = super::write(&super::super::tests::sample_doc()).unwrap();
        let parts = read_zip(&bytes);
        let names: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names[0], "[Content_Types].xml");
        for required in ["word/document.xml", "word/styles.xml", "word/footnotes.xml", "word/header1.xml", "word/numbering.xml"] {
            assert!(names.contains(&required), "{required}");
        }
        for (name, text) in &parts {
            well_formed(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let doc = &parts.iter().find(|(n, _)| n == "word/document.xml").unwrap().1;
        assert!(doc.contains("<w:pStyle w:val=\"Heading1\"/>"));
        assert!(doc.contains("Quarterly &lt;report&gt; &amp; notes"));
        assert!(doc.contains("<w:footnoteReference w:id=\"1\"/>"));
        assert!(doc.contains("<w:numId w:val=\"1\"/>"));
        assert!(doc.contains("<w:pageBreakBefore/>"));
        assert!(doc.contains("<w:gridCol w:w=\"2880\"/>"));
        let notes = &parts.iter().find(|(n, _)| n == "word/footnotes.xml").unwrap().1;
        assert!(notes.contains("Source: ledger."));
    }
}
