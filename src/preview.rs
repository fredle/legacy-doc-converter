//! The preview pane: a converted document drawn in the window before
//! anything is saved. Text documents read like a page; spreadsheets show a
//! grid with column letters and row numbers.

use eframe::egui::{self, Color32, FontFamily, FontId, Rect, Sense, Stroke, pos2, vec2};

use crate::model::{Align, Block, Para, Run, Sheet, Style, TextDoc, Workbook};
use crate::theme::{self, Palette};

/// More than this many blocks are not drawn; the saved file has them all.
const MAX_BLOCKS: usize = 600;

fn is_mono(style: &Style) -> bool {
    let f = style.font.as_deref().unwrap_or("").to_ascii_lowercase();
    ["courier", "mono", "pica", "elite", "typewriter", "letter gothic"].iter().any(|m| f.contains(m))
}

fn format_for(style: &Style, p: Palette, dark: bool, base: f32) -> egui::TextFormat {
    let size = (style.size.unwrap_or(12.0) * base / 12.0).clamp(9.0, 30.0);
    let small = style.superscript || style.subscript;
    let size = if small { size * 0.72 } else { size };
    let family = if is_mono(style) {
        FontFamily::Monospace
    } else if style.bold {
        theme::semibold()
    } else {
        FontFamily::Proportional
    };
    // The document's own colours only where they stay readable.
    let color = match style.color {
        Some(c) if !dark => Color32::from_rgb(c[0], c[1], c[2]),
        _ => p.text,
    };
    egui::TextFormat {
        font_id: FontId::new(size, family),
        color,
        italics: style.italic,
        underline: if style.underline { Stroke::new(1.0, color) } else { Stroke::NONE },
        strikethrough: if style.strike { Stroke::new(1.0, color) } else { Stroke::NONE },
        background: style.highlight.filter(|_| !dark).map_or(Color32::TRANSPARENT, |c| Color32::from_rgb(c[0], c[1], c[2])),
        valign: if style.superscript { egui::Align::TOP } else { egui::Align::BOTTOM },
        ..Default::default()
    }
}

/// The paragraph as one laid-out text, wrapped to `width`.
pub fn para_job(para: &Para, p: Palette, dark: bool, width: f32, base: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut last = Style::default();
    if let Some(item) = &para.list {
        let style = para.runs.iter().find_map(|r| if let Run::Text(_, s) = r { Some(s.clone()) } else { None }).unwrap_or_default();
        job.append(&format!("{}  ", item.label), 0.0, format_for(&style, p, dark, base));
    }
    for run in &para.runs {
        match run {
            Run::Text(t, s) => {
                last = s.clone();
                job.append(t, 0.0, format_for(s, p, dark, base));
            }
            Run::Tab => job.append("\t", 0.0, format_for(&last, p, dark, base)),
            Run::LineBreak => job.append("\n", 0.0, format_for(&last, p, dark, base)),
            Run::NoteRef(i) => {
                let s = Style { superscript: true, ..last.clone() };
                let mut f = format_for(&s, p, dark, base);
                f.color = p.accent_text;
                job.append(&(i + 1).to_string(), 0.0, f);
            }
            Run::PageNumber => job.append("1", 0.0, format_for(&last, p, dark, base)),
        }
    }
    if job.text.is_empty() {
        job.append(" ", 0.0, format_for(&last, p, dark, base));
    }
    job.wrap.max_width = width.max(40.0);
    job.halign = match para.align {
        Align::Center => egui::Align::Center,
        Align::Right => egui::Align::RIGHT,
        _ => egui::Align::LEFT,
    };
    job.justify = para.align == Align::Justify;
    job
}

fn paragraph(ui: &mut egui::Ui, para: &Para, p: Palette, dark: bool, base: f32) {
    if para.page_break_before {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        let y = rect.center().y;
        let mut x = rect.left();
        while x < rect.right() {
            ui.painter().line_segment([pos2(x, y), pos2((x + 6.0).min(rect.right()), y)], Stroke::new(1.0, p.border));
            x += 11.0;
        }
    }
    if para.space_before > 0.0 {
        ui.add_space((para.space_before * 0.8).min(24.0));
    }
    let indent = ((para.indent + para.list.as_ref().map_or(0.0, |l| 0.25 * l.level as f32)) * 48.0).min(ui.available_width() * 0.5);
    let width = ui.available_width() - indent;
    let job = para_job(para, p, dark, width, base);
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
    let x = match para.align {
        Align::Center => rect.left() + indent + width / 2.0,
        Align::Right => rect.right(),
        _ => rect.left() + indent,
    };
    ui.painter().galley(pos2(x, rect.top()), galley, p.text);
    if para.space_after > 0.0 {
        ui.add_space((para.space_after * 0.8).min(24.0));
    }
}

fn table(ui: &mut egui::Ui, t: &crate::model::Table, p: Palette, dark: bool, base: f32) {
    let n = t.column_count();
    let width = ui.available_width();
    let total: f32 = t.columns.iter().take(n).sum();
    let cols: Vec<f32> = if t.columns.len() >= n && total > 0.0 {
        // The source's widths at about screen size, narrowed to fit.
        let per_inch = (width / total).min(84.0);
        t.columns.iter().take(n).map(|w| w * per_inch).collect()
    } else {
        vec![width / n as f32; n]
    };
    ui.add_space(4.0);
    for row in &t.rows {
        // Lay out each cell's text, then draw the row at its tallest cell.
        let mut cells = Vec::new();
        let mut col = 0;
        for cell in row {
            if col >= n {
                break;
            }
            if cell.covered {
                col += 1;
                continue;
            }
            let span = (cell.col_span.max(1) as usize).min(n - col);
            let x: f32 = cols[..col].iter().sum();
            let w: f32 = cols[col..col + span].iter().sum();
            let galleys: Vec<_> = crate::write::flatten_paras(&cell.blocks)
                .iter()
                .map(|para| (para.align, ui.painter().layout_job(para_job(para, p, dark, w - 12.0, base))))
                .collect();
            cells.push((x, w, galleys));
            col += span;
        }
        let height = cells
            .iter()
            .map(|(_, _, g)| g.iter().map(|(_, g)| g.size().y).sum::<f32>())
            .fold(0.0, f32::max)
            + 8.0;
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        for (x, w, galleys) in cells {
            let cell = Rect::from_min_size(pos2(rect.left() + x, rect.top()), vec2(w, height));
            ui.painter().rect_stroke(cell, 0, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            let mut y = cell.top() + 4.0;
            for (align, g) in galleys {
                let h = g.size().y;
                // Aligned text is laid out around its anchor point.
                let x = match align {
                    Align::Right => cell.right() - 6.0,
                    Align::Center => cell.center().x,
                    _ => cell.left() + 6.0,
                };
                ui.painter().galley(pos2(x, y), g, p.text);
                y += h;
            }
        }
    }
    ui.add_space(6.0);
}

/// Draws a text document, scrolling, inside the current area.
pub fn text(ui: &mut egui::Ui, doc: &TextDoc, p: Palette) {
    let dark = ui.ctx().theme() == egui::Theme::Dark;
    let base = 14.0;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.set_width(ui.available_width() - 8.0);
        if doc.body.is_empty() {
            ui.label(egui::RichText::new("This document has no text.").color(p.muted));
        }
        for block in doc.body.iter().take(MAX_BLOCKS) {
            match block {
                Block::Para(para) => paragraph(ui, para, p, dark, base),
                Block::Table(t) => table(ui, t, p, dark, base),
            }
        }
        if doc.body.len() > MAX_BLOCKS {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "The preview stops here. The converted file has all {} paragraphs.",
                    doc.body.len()
                ))
                .font(theme::small())
                .color(p.muted),
            );
        }
        if !doc.notes.is_empty() {
            ui.add_space(12.0);
            theme::section_label(ui, "Notes", p);
            for (i, note) in doc.notes.iter().enumerate() {
                for (j, para) in crate::write::flatten_paras(&note.blocks).iter().enumerate() {
                    let mut para = para.clone();
                    if j == 0 {
                        para.runs.insert(0, Run::Text(format!("{}. ", i + 1), Style::default()));
                    }
                    paragraph(ui, &para, p, dark, 12.5);
                }
            }
        }
    });
}

const ROW_H: f32 = 24.0;
const HEAD_W: f32 = 44.0;

fn column_px(sheet: &Sheet, col: usize) -> f32 {
    sheet.columns.get(col).map_or(80.0, |w| (w * 1.25).clamp(44.0, 260.0))
}

/// Draws one sheet of a workbook as a grid. Returns a new sheet index when
/// a sheet tab is clicked.
pub fn sheets(ui: &mut egui::Ui, book: &Workbook, current: usize, p: Palette) -> Option<usize> {
    let mut chosen = None;
    let current = current.min(book.sheets.len().saturating_sub(1));
    if book.sheets.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            for (i, sheet) in book.sheets.iter().enumerate() {
                let on = i == current;
                let (fg, bg) = if on { (p.accent_text, p.accent_soft) } else { (p.muted, p.track) };
                let r = theme::pill(ui, &sheet.name, fg, bg).interact(Sense::click());
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    chosen = Some(i);
                }
            }
        });
        ui.add_space(4.0);
    }
    let Some(sheet) = book.sheets.get(current) else { return chosen };
    let (rows, cols) = sheet.extent();
    if rows == 0 {
        ui.label(egui::RichText::new("This sheet is empty.").color(p.muted));
        return chosen;
    }
    let cols = (cols as usize).max(1);
    let widths: Vec<f32> = (0..cols).map(|c| column_px(sheet, c)).collect();
    let lefts: Vec<f32> = widths.iter().scan(HEAD_W, |x, w| { let l = *x; *x += w; Some(l) }).collect();
    let total_w = HEAD_W + widths.iter().sum::<f32>();
    let total_h = ROW_H * (rows as f32 + 1.0);
    // Cell lookup by row.
    let mut by_row: Vec<std::ops::Range<usize>> = vec![0..0; rows as usize];
    let mut i = 0;
    while i < sheet.cells.len() {
        let r = sheet.cells[i].row as usize;
        let start = i;
        while i < sheet.cells.len() && sheet.cells[i].row as usize == r {
            i += 1;
        }
        if r < by_row.len() {
            by_row[r] = start..i;
        }
    }
    let font = FontId::new(13.0, FontFamily::Proportional);
    let bold = FontId::new(13.0, theme::semibold());
    egui::ScrollArea::both().auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
        let (rect, _) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::hover());
        let painter = ui.painter();
        let origin = rect.min;
        let first = ((viewport.top() / ROW_H).floor() as i64 - 1).max(0) as usize;
        let last = (((viewport.bottom() / ROW_H).ceil() as usize) + 1).min(rows as usize);
        // Cells.
        for r in first..last {
            let y = origin.y + ROW_H * (r as f32 + 1.0);
            if r % 2 == 1 {
                painter.rect_filled(Rect::from_min_size(pos2(origin.x + HEAD_W, y), vec2(total_w - HEAD_W, ROW_H)), 0, p.hover);
            }
            for cell in &sheet.cells[by_row[r].clone()] {
                let c = cell.col as usize;
                if c >= cols {
                    continue;
                }
                let text = cell.display();
                let is_number = matches!(cell.value, crate::model::Value::Number(_) | crate::model::Value::Bool(_));
                let f = if cell.bold { bold.clone() } else { font.clone() };
                // Text spills into empty cells to the right, as in a spreadsheet.
                let mut room = widths[c] - 10.0;
                if !is_number {
                    let next_filled = sheet.cells[by_row[r].clone()]
                        .iter()
                        .map(|x| x.col as usize)
                        .filter(|&x| x > c)
                        .min()
                        .unwrap_or(cols)
                        .min(cols);
                    for w in &widths[c + 1..next_filled] {
                        if room > 600.0 {
                            break;
                        }
                        room += w;
                    }
                }
                let galley = theme::truncated(painter, &text.replace('\n', " "), f, p.text, room.max(8.0));
                let align_right = match cell.align {
                    Some(Align::Right) => true,
                    Some(Align::Center) | Some(Align::Left) | Some(Align::Justify) => false,
                    None => is_number,
                };
                let x = if align_right {
                    origin.x + lefts[c] + widths[c] - 5.0 - galley.size().x
                } else if cell.align == Some(Align::Center) {
                    origin.x + lefts[c] + (widths[c] - galley.size().x) / 2.0
                } else {
                    origin.x + lefts[c] + 5.0
                };
                painter.galley(pos2(x, y + (ROW_H - galley.size().y) / 2.0), galley, p.text);
            }
            painter.line_segment(
                [pos2(origin.x, y + ROW_H), pos2(origin.x + total_w, y + ROW_H)],
                Stroke::new(1.0, p.border.gamma_multiply(0.6)),
            );
        }
        // Gridlines between columns.
        for (c, left) in lefts.iter().enumerate() {
            let x = origin.x + left + widths[c];
            painter.line_segment([pos2(x, origin.y), pos2(x, origin.y + total_h)], Stroke::new(1.0, p.border.gamma_multiply(0.6)));
        }
        // Row numbers, kept in view on the left.
        let head_x = viewport.left() + origin.x;
        painter.rect_filled(Rect::from_min_size(pos2(head_x, origin.y), vec2(HEAD_W, total_h)), 0, p.track);
        for r in first..last {
            let y = origin.y + ROW_H * (r as f32 + 1.0);
            let g = painter.layout_no_wrap((r + 1).to_string(), theme::small(), p.muted);
            painter.galley(pos2(head_x + HEAD_W - 8.0 - g.size().x, y + (ROW_H - g.size().y) / 2.0), g, p.muted);
        }
        // Column letters, kept in view at the top.
        let head_y = viewport.top() + origin.y;
        painter.rect_filled(Rect::from_min_size(pos2(origin.x, head_y), vec2(total_w, ROW_H)), 0, p.track);
        for c in 0..cols {
            let g = painter.layout_no_wrap(crate::model::column_name(c as u32), theme::small(), p.muted);
            let x = origin.x + lefts[c] + (widths[c] - g.size().x) / 2.0;
            painter.galley(pos2(x, head_y + (ROW_H - g.size().y) / 2.0), g, p.muted);
        }
        painter.rect_filled(Rect::from_min_size(pos2(head_x, head_y), vec2(HEAD_W, ROW_H)), 0, p.track);
    });
    chosen
}
