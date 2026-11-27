//! HTML: one self-contained page with inline styles, footnotes linked at
//! the end.

use super::{note_mark, xml_escape};
use crate::model::{Align, Block, Para, Run, Style, TextDoc};

fn esc(s: &str) -> String {
    xml_escape(s)
}

fn span_css(s: &Style) -> String {
    let mut css = String::new();
    if let Some(f) = &s.font {
        css += &format!("font-family:'{}';", f.replace(['\'', '"', ';', '<', '>'], ""));
    }
    if let Some(size) = s.size {
        css += &format!("font-size:{size}pt;");
    }
    if let Some([r, g, b]) = s.color {
        css += &format!("color:#{r:02x}{g:02x}{b:02x};");
    }
    if let Some([r, g, b]) = s.highlight {
        css += &format!("background:#{r:02x}{g:02x}{b:02x};");
    }
    css
}

fn runs(out: &mut String, runs_: &[Run]) {
    for run in runs_ {
        match run {
            Run::Text(t, s) => {
                let mut open = String::new();
                let mut close = String::new();
                for (on, tag) in [
                    (s.bold, "b"),
                    (s.italic, "i"),
                    (s.underline, "u"),
                    (s.strike, "s"),
                    (s.superscript, "sup"),
                    (s.subscript, "sub"),
                ] {
                    if on {
                        open += &format!("<{tag}>");
                        close.insert_str(0, &format!("</{tag}>"));
                    }
                }
                let css = span_css(s);
                if !css.is_empty() {
                    open.insert_str(0, &format!("<span style=\"{css}\">"));
                    close += "</span>";
                }
                out.push_str(&open);
                out.push_str(&esc(t));
                out.push_str(&close);
            }
            Run::Tab => out.push_str("<span class=\"tab\"></span>"),
            Run::LineBreak => out.push_str("<br>"),
            Run::NoteRef(i) => {
                let m = note_mark(*i);
                out.push_str(&format!("<sup><a id=\"ref{m}\" href=\"#note{m}\">{m}</a></sup>"));
            }
            Run::PageNumber => {}
        }
    }
}

fn para(out: &mut String, p: &Para) {
    let tag = match p.heading {
        Some(level) => format!("h{level}"),
        None => "p".into(),
    };
    let mut css = String::new();
    match p.align {
        Align::Left => {}
        Align::Center => css += "text-align:center;",
        Align::Right => css += "text-align:right;",
        Align::Justify => css += "text-align:justify;",
    }
    let indent = p.indent + p.list.as_ref().map_or(0.0, |l| 0.3 * l.level as f32);
    if indent > 0.0 {
        css += &format!("margin-left:{indent:.2}in;");
    }
    if p.first_line != 0.0 && p.list.is_none() {
        css += &format!("text-indent:{:.2}in;", p.first_line);
    }
    if p.space_before > 0.0 {
        css += &format!("margin-top:{:.1}pt;", p.space_before);
    }
    if p.space_after > 0.0 {
        css += &format!("margin-bottom:{:.1}pt;", p.space_after);
    }
    if (p.line_spacing - 1.0).abs() > 0.05 {
        css += &format!("line-height:{:.2};", p.line_spacing * 1.15);
    }
    if p.page_break_before {
        css += "break-before:page;";
    }
    out.push_str(&format!("<{tag}"));
    if !css.is_empty() {
        out.push_str(&format!(" style=\"{css}\""));
    }
    out.push('>');
    if let Some(item) = &p.list {
        out.push_str(&format!("<span class=\"label\">{}</span>", esc(&item.label)));
    }
    if p.is_empty() {
        out.push_str("<br>");
    }
    runs(out, &p.runs);
    out.push_str(&format!("</{tag}>\n"));
}

fn blocks(out: &mut String, blocks_: &[Block]) {
    for block in blocks_ {
        match block {
            Block::Para(p) => para(out, p),
            Block::Table(t) => {
                out.push_str("<table>\n");
                if !t.columns.is_empty() {
                    out.push_str("<colgroup>");
                    for w in &t.columns {
                        out.push_str(&format!("<col style=\"width:{w:.2}in\">"));
                    }
                    out.push_str("</colgroup>\n");
                }
                for row in &t.rows {
                    out.push_str("<tr>");
                    for cell in row.iter().filter(|c| !c.covered) {
                        out.push_str("<td");
                        if cell.col_span > 1 {
                            out.push_str(&format!(" colspan=\"{}\"", cell.col_span));
                        }
                        if cell.row_span > 1 {
                            out.push_str(&format!(" rowspan=\"{}\"", cell.row_span));
                        }
                        out.push('>');
                        blocks(out, &cell.blocks);
                        out.push_str("</td>");
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
        }
    }
}

pub fn write(doc: &TextDoc) -> String {
    let title = doc.meta.title.clone().unwrap_or_else(|| "Document".into());
    let mut out = format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n",
        esc(&title)
    );
    if let Some(a) = &doc.meta.author {
        out += &format!("<meta name=\"author\" content=\"{}\">\n", esc(a));
    }
    out += &format!(
        "<style>\nbody {{ font-family: 'Times New Roman', serif; font-size: 12pt; max-width: {:.2}in; margin: 2em auto; padding: 0 1em; }}\n\
         p, h1, h2, h3, h4, h5, h6 {{ margin: 0; }}\n\
         .tab {{ display: inline-block; width: 0.5in; }}\n\
         .label {{ display: inline-block; min-width: 0.3in; }}\n\
         table {{ border-collapse: collapse; margin: 0.5em 0; }}\n\
         td {{ border: 1px solid #999; padding: 2px 6px; vertical-align: top; }}\n\
         .notes {{ margin-top: 2em; border-top: 1px solid #999; font-size: 10pt; }}\n\
         </style>\n</head>\n<body>\n",
        doc.page.text_width()
    );
    blocks(&mut out, &doc.body);
    if !doc.notes.is_empty() {
        out.push_str("<div class=\"notes\">\n");
        for (i, note) in doc.notes.iter().enumerate() {
            let m = note_mark(i);
            out.push_str(&format!("<div id=\"note{m}\"><a href=\"#ref{m}\">{m}</a>. "));
            blocks(&mut out, &note.blocks);
            out.push_str("</div>\n");
        }
        out.push_str("</div>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_escaped_styled_html() {
        let html = super::write(&super::super::tests::sample_doc());
        assert!(html.contains("<h1 style=\"text-align:center;\"><span style=\"font-family:'Arial';font-size:16pt;\"><b>Quarterly &lt;report&gt; &amp; notes</b></span></h1>"));
        assert!(html.contains("<i><u>sharply</u></i><sup><a id=\"ref1\" href=\"#note1\">1</a></sup>"));
        assert!(html.contains("<td>"));
        assert!(html.contains("break-before:page;"));
        assert!(html.contains("<div id=\"note1\">"));
    }
}
