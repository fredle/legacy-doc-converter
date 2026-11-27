//! Plain text: one line per paragraph, tables as tab-separated rows, notes
//! at the end. UTF-8 with Windows line endings.

use super::{note_mark, para_text};
use crate::model::Block;

fn blocks(out: &mut Vec<String>, blocks_: &[Block]) {
    for block in blocks_ {
        match block {
            Block::Para(p) => {
                if p.page_break_before && !out.is_empty() {
                    out.push(String::new());
                }
                out.push(para_text(p));
            }
            Block::Table(t) => {
                for row in &t.rows {
                    let cells: Vec<String> = row
                        .iter()
                        .filter(|c| !c.covered)
                        .map(|c| {
                            let mut lines = Vec::new();
                            blocks(&mut lines, &c.blocks);
                            lines.join(" ").replace(['\t', '\n'], " ")
                        })
                        .collect();
                    out.push(cells.join("\t"));
                }
            }
        }
    }
}

pub fn write(doc: &crate::model::TextDoc) -> String {
    let mut lines = Vec::new();
    blocks(&mut lines, &doc.body);
    if !doc.notes.is_empty() {
        lines.push(String::new());
        lines.push("Notes".into());
        for (i, note) in doc.notes.iter().enumerate() {
            let mut text = Vec::new();
            blocks(&mut text, &note.blocks);
            lines.push(format!("[{}] {}", note_mark(i), text.join(" ").trim()));
        }
    }
    let mut out = lines.join("\r\n").replace('\n', "\r\n").replace("\r\r\n", "\r\n");
    out.push_str("\r\n");
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_paragraphs_tables_and_notes() {
        let text = super::write(&super::super::tests::sample_doc());
        assert!(text.starts_with("Quarterly <report> & notes\r\n"));
        assert!(text.contains("Sales rose sharply[1]\tcafé, naïve, 東京\r\nsecond line\r\n"));
        assert!(text.contains("1. first point\r\n"));
        assert!(text.contains("Item\tCost\r\nPaper\t4.50\r\n"));
        assert!(text.ends_with("Notes\r\n[1] Source: ledger.\r\n"));
    }
}
