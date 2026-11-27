//! PDF: the document laid out on its own page size with Windows' Times New
//! Roman, Arial or Courier New (whichever is closest to the source font),
//! embedded as subsets. Paragraph alignment, indents, spacing, lists,
//! tables, page breaks, a header and footer with page numbers, and notes
//! collected at the end.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;

use super::font::{Font, load_system};
use crate::model::{Align, Block, Para, Run, Style, Table, TextDoc};

const DEFAULT_SIZE: f32 = 12.0;
const TAB: f32 = 36.0;
const CELL_PAD: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Family {
    Serif,
    Sans,
    Mono,
}

fn family_of(name: Option<&str>) -> Family {
    let n = name.unwrap_or("").to_ascii_lowercase();
    const MONO: [&str; 8] = ["courier", "mono", "letter gothic", "pica", "elite", "prestige", "typewriter", "consol"];
    const SANS: [&str; 12] = [
        "arial", "helvetica", "univers", "swiss", "sans", "tahoma", "verdana", "calibri", "segoe", "gothic", "futura", "optima",
    ];
    if MONO.iter().any(|m| n.contains(m)) {
        Family::Mono
    } else if SANS.iter().any(|s| n.contains(s)) {
        Family::Sans
    } else {
        Family::Serif
    }
}

fn font_file(family: Family, bold: bool, italic: bool) -> &'static str {
    match (family, bold, italic) {
        (Family::Serif, false, false) => "times.ttf",
        (Family::Serif, true, false) => "timesbd.ttf",
        (Family::Serif, false, true) => "timesi.ttf",
        (Family::Serif, true, true) => "timesbi.ttf",
        (Family::Sans, false, false) => "arial.ttf",
        (Family::Sans, true, false) => "arialbd.ttf",
        (Family::Sans, false, true) => "ariali.ttf",
        (Family::Sans, true, true) => "arialbi.ttf",
        (Family::Mono, false, false) => "cour.ttf",
        (Family::Mono, true, false) => "courbd.ttf",
        (Family::Mono, false, true) => "couri.ttf",
        (Family::Mono, true, true) => "courbi.ttf",
    }
}

/// For characters the main fonts lack (Greek and Cyrillic are in them;
/// East Asian scripts are not).
const FALLBACKS: [&str; 4] = ["segoeui.ttf", "msyh.ttc", "YuGothR.ttc", "malgun.ttf"];

struct UsedFont {
    font: Font,
    used: BTreeSet<u16>,
    /// The text each glyph stands for, for copy and search.
    text: BTreeMap<u16, char>,
}

#[derive(Default)]
struct Fonts {
    loaded: Vec<UsedFont>,
    by_file: HashMap<&'static str, Option<usize>>,
}

impl Fonts {
    fn load(&mut self, file: &'static str) -> Option<usize> {
        if let Some(i) = self.by_file.get(file) {
            return *i;
        }
        let index = load_system(file).map(|font| {
            self.loaded.push(UsedFont { font, used: BTreeSet::new(), text: BTreeMap::new() });
            self.loaded.len() - 1
        });
        self.by_file.insert(file, index);
        index
    }

    /// The font for a style, falling back to any font that loads.
    fn primary(&mut self, style: &Style) -> Option<usize> {
        let family = family_of(style.font.as_deref());
        self.load(font_file(family, style.bold, style.italic))
            .or_else(|| self.load(font_file(family, false, false)))
            .or_else(|| self.load("times.ttf"))
            .or_else(|| self.load("arial.ttf"))
    }

    /// Font and glyph for a character.
    fn pick(&mut self, primary: usize, c: char) -> (usize, u16) {
        let g = self.loaded[primary].font.glyph(c);
        if g != 0 || c.is_whitespace() {
            return (primary, g);
        }
        for file in FALLBACKS {
            if let Some(i) = self.load(file) {
                let g = self.loaded[i].font.glyph(c);
                if g != 0 {
                    return (i, g);
                }
            }
        }
        (primary, 0)
    }

    fn width(&self, font: usize, glyph: u16, size: f32) -> f32 {
        let f = &self.loaded[font].font;
        f.advance(glyph) as f32 * size / f.units_per_em as f32
    }

    fn ascent(&self, font: usize, size: f32) -> f32 {
        let f = &self.loaded[font].font;
        f.ascent as f32 * size / f.units_per_em as f32
    }

    fn descent(&self, font: usize, size: f32) -> f32 {
        let f = &self.loaded[font].font;
        -(f.descent as f32) * size / f.units_per_em as f32
    }
}

/// Glyphs in one font and style, ready to place.
#[derive(Clone, Debug)]
struct Frag {
    font: usize,
    size: f32,
    glyphs: Vec<u16>,
    width: f32,
    rise: f32,
    color: [u8; 3],
    underline: bool,
    strike: bool,
    highlight: Option<[u8; 3]>,
}

#[derive(Clone, Debug)]
enum Item {
    /// An unbreakable run of glyphs (a word, possibly in several styles).
    Word(Vec<Frag>, f32),
    Space(Frag),
    Tab(f32),
    Break,
}

/// One laid-out line: its pieces at x offsets from the line's left edge.
struct Line {
    frags: Vec<(f32, Frag)>,
    ascent: f32,
    height: f32,
}

/// Something to draw, with y measured down from the top of its block.
enum Op {
    Text { x: f32, y: f32, frag: Frag },
    Rect { x: f32, y: f32, w: f32, h: f32, fill: Option<[u8; 3]> },
    Line { x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: [u8; 3] },
}

struct Layout<'a> {
    doc: &'a TextDoc,
    fonts: Fonts,
    page_w: f32,
    page_h: f32,
    left: f32,
    top: f32,
    bottom: f32,
    width: f32,
    pages: Vec<Vec<Op>>,
    y: f32,
    page_number: usize,
}

fn rgb(c: [u8; 3]) -> String {
    format!("{:.3} {:.3} {:.3}", c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0)
}

impl<'a> Layout<'a> {
    fn frag(&mut self, style: &Style, text: &str) -> Vec<Frag> {
        let mut size = style.size.unwrap_or(DEFAULT_SIZE).clamp(4.0, 96.0);
        let mut rise = 0.0;
        if style.superscript {
            rise = size * 0.33;
            size *= 0.65;
        } else if style.subscript {
            rise = -size * 0.12;
            size *= 0.65;
        }
        let Some(primary) = self.fonts.primary(style) else { return Vec::new() };
        let mut out: Vec<Frag> = Vec::new();
        for c in text.chars() {
            let (font, glyph) = self.fonts.pick(primary, c);
            let w = self.fonts.width(font, glyph, size);
            let used = &mut self.fonts.loaded[font];
            used.used.insert(glyph);
            used.text.entry(glyph).or_insert(c);
            match out.last_mut() {
                Some(f) if f.font == font => {
                    f.glyphs.push(glyph);
                    f.width += w;
                }
                _ => out.push(Frag {
                    font,
                    size,
                    glyphs: vec![glyph],
                    width: w,
                    rise,
                    color: style.color.unwrap_or([0, 0, 0]),
                    underline: style.underline,
                    strike: style.strike,
                    highlight: style.highlight,
                }),
            }
        }
        out
    }

    /// Breaks the runs into words, spaces, tabs and breaks.
    fn items(&mut self, runs: &[Run], page: Option<usize>) -> Vec<Item> {
        let mut items = Vec::new();
        let mut word: Vec<Frag> = Vec::new();
        let flush = |word: &mut Vec<Frag>, items: &mut Vec<Item>| {
            if !word.is_empty() {
                let w = word.iter().map(|f| f.width).sum();
                items.push(Item::Word(std::mem::take(word), w));
            }
        };
        let mut last_style = Style::default();
        for run in runs {
            match run {
                Run::Text(text, style) => {
                    last_style = style.clone();
                    let mut piece = String::new();
                    for c in text.chars() {
                        if c == ' ' || c == '\u{3000}' {
                            if !piece.is_empty() {
                                word.extend(self.frag(style, &piece));
                                piece.clear();
                            }
                            flush(&mut word, &mut items);
                            if let Some(f) = self.frag(style, " ").into_iter().next() {
                                items.push(Item::Space(f));
                            }
                        } else {
                            piece.push(c);
                            // Let East Asian text break between characters.
                            if ('\u{2E80}'..='\u{9FFF}').contains(&c) || ('\u{AC00}'..='\u{D7AF}').contains(&c) {
                                word.extend(self.frag(style, &piece));
                                piece.clear();
                                flush(&mut word, &mut items);
                            }
                        }
                    }
                    if !piece.is_empty() {
                        word.extend(self.frag(style, &piece));
                    }
                }
                Run::Tab => {
                    flush(&mut word, &mut items);
                    items.push(Item::Tab(last_style.size.unwrap_or(DEFAULT_SIZE)));
                }
                Run::LineBreak => {
                    flush(&mut word, &mut items);
                    items.push(Item::Break);
                }
                Run::NoteRef(i) => {
                    let style = Style { superscript: true, ..last_style.clone() };
                    word.extend(self.frag(&style, &(i + 1).to_string()));
                }
                Run::PageNumber => {
                    let n = page.map_or("1".to_owned(), |p| p.to_string());
                    word.extend(self.frag(&last_style, &n));
                }
            }
        }
        flush(&mut word, &mut items);
        items
    }

    /// Splits a word wider than `max` into pieces that fit.
    fn split_word(frags: Vec<Frag>, max: f32, fonts: &Fonts) -> Vec<(Vec<Frag>, f32)> {
        let mut out = Vec::new();
        let mut cur: Vec<Frag> = Vec::new();
        let mut cur_w = 0.0;
        for f in frags {
            for &g in &f.glyphs {
                let w = fonts.width(f.font, g, f.size);
                if cur_w + w > max && cur_w > 0.0 {
                    out.push((std::mem::take(&mut cur), cur_w));
                    cur_w = 0.0;
                }
                match cur.last_mut() {
                    Some(last) if last.font == f.font && last.size == f.size && last.color == f.color => {
                        last.glyphs.push(g);
                        last.width += w;
                    }
                    _ => cur.push(Frag { glyphs: vec![g], width: w, ..f.clone() }),
                }
                cur_w += w;
            }
        }
        if !cur.is_empty() {
            out.push((cur, cur_w));
        }
        out
    }

    /// Lays out a paragraph's runs into lines of width `width`.
    /// `first_indent` is where the first line starts, `indent` the others.
    fn lines(&mut self, runs: &[Run], width: f32, indent: f32, first_indent: f32, align: Align, spacing: f32, page: Option<usize>) -> Vec<Line> {
        let mut items = self.items(runs, page);
        // Fallback line height for empty lines.
        let empty_size = runs
            .iter()
            .find_map(|r| if let Run::Text(_, s) = r { s.size } else { None })
            .unwrap_or(DEFAULT_SIZE);
        let mut lines = Vec::new();
        let mut cur: Vec<(f32, Item)> = Vec::new();
        let mut x = first_indent;
        let mut line_start = first_indent;
        let mut ended_by_break = false;
        let finish = |cur: &mut Vec<(f32, Item)>, lines: &mut Vec<Line>, start: f32, fonts: &Fonts, justify: bool, ended: bool| {
            // Trailing spaces do not count.
            while matches!(cur.last(), Some((_, Item::Space(_)))) {
                cur.pop();
            }
            let used = cur
                .last()
                .map_or(start, |(x, item)| x + match item {
                    Item::Word(_, w) => *w,
                    Item::Space(f) => f.width,
                    _ => 0.0,
                });
            let slack = (width - used).max(0.0);
            let spaces = cur.iter().filter(|(_, i)| matches!(i, Item::Space(_))).count();
            let after_tab = cur.iter().rposition(|(_, i)| matches!(i, Item::Tab(_))).map_or(0, |p| p + 1);
            let (shift, per_space) = match align {
                Align::Center => (slack / 2.0, 0.0),
                Align::Right => (slack, 0.0),
                Align::Justify if justify && !ended && spaces > 0 && cur.len() > after_tab => (0.0, slack / spaces as f32),
                _ => (0.0, 0.0),
            };
            let mut frags = Vec::new();
            let mut extra = 0.0;
            let (mut ascent, mut descent) = (0.0f32, 0.0f32);
            for (x, item) in cur.drain(..) {
                match item {
                    Item::Word(fs, _) => {
                        let mut fx = x + shift + extra;
                        for f in fs {
                            ascent = ascent.max(fonts.ascent(f.font, f.size) + f.rise.max(0.0));
                            descent = descent.max(fonts.descent(f.font, f.size));
                            let w = f.width;
                            frags.push((fx, f));
                            fx += w;
                        }
                    }
                    Item::Space(f) => {
                        ascent = ascent.max(fonts.ascent(f.font, f.size));
                        descent = descent.max(fonts.descent(f.font, f.size));
                        // Spaces carry underline across words.
                        if f.underline || f.highlight.is_some() || f.strike {
                            let w = f.width + per_space;
                            frags.push((x + shift + extra, Frag { glyphs: Vec::new(), width: w, ..f }));
                        }
                        extra += per_space;
                    }
                    _ => {}
                }
            }
            if ascent == 0.0 {
                ascent = empty_size * 0.9;
                descent = empty_size * 0.25;
            }
            lines.push(Line { frags, ascent, height: (ascent + descent) * 1.08 * spacing });
        };
        let mut i = 0;
        while i < items.len() {
            let item = items[i].clone();
            match item {
                Item::Break => {
                    finish(&mut cur, &mut lines, line_start, &self.fonts, true, true);
                    x = indent;
                    line_start = indent;
                    ended_by_break = true;
                }
                Item::Tab(_) => {
                    let next = ((x / TAB).floor() + 1.0) * TAB;
                    if next > width && !cur.is_empty() {
                        finish(&mut cur, &mut lines, line_start, &self.fonts, true, false);
                        x = indent;
                        line_start = indent;
                        continue;
                    }
                    cur.push((x, Item::Tab(0.0)));
                    x = next.min(width);
                    ended_by_break = false;
                }
                Item::Space(ref f) => {
                    if !cur.is_empty() {
                        let w = f.width;
                        cur.push((x, item));
                        x += w;
                    }
                }
                Item::Word(frags, w) => {
                    if x + w > width && !cur.is_empty() {
                        finish(&mut cur, &mut lines, line_start, &self.fonts, true, false);
                        x = indent;
                        line_start = indent;
                        continue;
                    }
                    if w > width - x {
                        let pieces = Self::split_word(frags, (width - x).max(10.0), &self.fonts);
                        let rest: Vec<Item> = pieces.into_iter().map(|(f, w)| Item::Word(f, w)).collect();
                        items.splice(i..=i, rest);
                        let Item::Word(frags, w) = items[i].clone() else { unreachable!() };
                        cur.push((x, Item::Word(frags, w)));
                        x += w;
                        if i + 1 < items.len() && matches!(items[i + 1], Item::Word(..)) {
                            finish(&mut cur, &mut lines, line_start, &self.fonts, false, false);
                            x = indent;
                            line_start = indent;
                        }
                    } else {
                        cur.push((x, Item::Word(frags, w)));
                        x += w;
                    }
                    ended_by_break = false;
                }
            }
            i += 1;
        }
        if !cur.is_empty() || lines.is_empty() || ended_by_break {
            finish(&mut cur, &mut lines, line_start, &self.fonts, false, true);
        }
        lines
    }

    fn new_page(&mut self) {
        self.pages.push(Vec::new());
        self.page_number += 1;
        self.y = self.top;
    }

    fn page_ops(&mut self) -> &mut Vec<Op> {
        if self.pages.is_empty() {
            self.new_page();
        }
        self.pages.last_mut().expect("a page")
    }

    fn place_line(&mut self, line: Line, x0: f32) {
        if self.y + line.height > self.bottom && self.y > self.top + 0.1 {
            self.new_page();
        }
        let baseline = self.y + line.ascent;
        let y = self.y;
        let height = line.height;
        let ops = self.page_ops();
        for (x, frag) in line.frags {
            if let Some(h) = frag.highlight {
                ops.push(Op::Rect { x: x0 + x, y, w: frag.width, h: height, fill: Some(h) });
            }
            if frag.underline {
                let uy = baseline + frag.size * 0.12;
                ops.push(Op::Line { x1: x0 + x, y1: uy, x2: x0 + x + frag.width, y2: uy, width: frag.size * 0.05, color: frag.color });
            }
            if frag.strike {
                let sy = baseline - frag.size * 0.28;
                ops.push(Op::Line { x1: x0 + x, y1: sy, x2: x0 + x + frag.width, y2: sy, width: frag.size * 0.05, color: frag.color });
            }
            if !frag.glyphs.is_empty() {
                ops.push(Op::Text { x: x0 + x, y: baseline - frag.rise, frag });
            }
        }
        self.y += height;
    }

    fn para(&mut self, p: &Para, x0: f32, width: f32) {
        if p.page_break_before && self.y > self.top + 0.1 {
            self.new_page();
        }
        if self.y > self.top + 0.1 {
            self.y += p.space_before;
        }
        let mut indent = p.indent * 72.0;
        let mut first = indent + p.first_line * 72.0;
        let mut runs = p.runs.clone();
        if let Some(item) = &p.list {
            indent += 18.0 * item.level as f32;
            first = indent - 18.0;
            let style = runs.iter().find_map(|r| if let Run::Text(_, s) = r { Some(s.clone()) } else { None }).unwrap_or_default();
            runs.insert(0, Run::Tab);
            runs.insert(0, Run::Text(item.label.clone(), style));
        }
        let first = first.max(0.0).min(width - 20.0);
        let indent = indent.max(0.0).min(width - 20.0);
        // Tabs in list items go to the text indent.
        let lines = if p.list.is_some() {
            self.list_lines(&runs, width, indent, first, p)
        } else {
            self.lines(&runs, width, indent, first, p.align, p.line_spacing, None)
        };
        for line in lines {
            self.place_line(line, x0);
        }
        self.y += p.space_after;
    }

    /// A list item: the label, then the text from the indent on.
    fn list_lines(&mut self, runs: &[Run], width: f32, indent: f32, first: f32, p: &Para) -> Vec<Line> {
        let label_runs = &runs[..1];
        let text_runs = &runs[2..];
        let mut label = self.lines(label_runs, width, first, first, Align::Left, p.line_spacing, None);
        let label_end = label.first().and_then(|l| l.frags.last().map(|(x, f)| x + f.width)).unwrap_or(first);
        let text_start = if label_end + 4.0 > indent { label_end + 6.0 } else { indent };
        let mut lines = self.lines(text_runs, width, indent, text_start, p.align, p.line_spacing, None);
        if let (Some(first_line), Some(label_line)) = (lines.first_mut(), label.pop()) {
            first_line.ascent = first_line.ascent.max(label_line.ascent);
            first_line.frags.splice(0..0, label_line.frags);
        }
        lines
    }

    fn table(&mut self, t: &Table, x0: f32, width: f32) {
        let n = t.column_count();
        let cols: Vec<f32> = if t.columns.len() >= n {
            let pts: Vec<f32> = t.columns.iter().take(n).map(|w| w * 72.0).collect();
            let total: f32 = pts.iter().sum();
            let scale = if total > width { width / total } else { 1.0 };
            pts.iter().map(|w| w * scale).collect()
        } else {
            vec![width / n as f32; n]
        };
        if self.y > self.top + 0.1 {
            self.y += 4.0;
        }
        for row in &t.rows {
            // Lay out every cell first to know the row's height.
            let mut cells: Vec<(f32, f32, Vec<Line>)> = Vec::new();
            let mut col = 0usize;
            for cell in row {
                if col >= n {
                    break;
                }
                if cell.covered {
                    col += 1;
                    continue;
                }
                let span = (cell.col_span.max(1) as usize).min(n - col);
                let x = cols[..col].iter().sum::<f32>();
                let w: f32 = cols[col..col + span].iter().sum();
                let inner = (w - 2.0 * CELL_PAD).max(10.0);
                let mut lines = Vec::new();
                for p in flatten(&cell.blocks) {
                    lines.extend(self.lines(&p.runs, inner, p.indent * 72.0, (p.indent + p.first_line).max(0.0) * 72.0, p.align, p.line_spacing, None));
                }
                cells.push((x, w, lines));
                col += span;
            }
            let content: f32 = cells.iter().map(|(_, _, l)| l.iter().map(|l| l.height).sum::<f32>()).fold(0.0, f32::max);
            let height = content + 2.0 * CELL_PAD;
            if self.y + height > self.bottom && self.y > self.top + 0.1 {
                self.new_page();
            }
            let top = self.y;
            let total_w: f32 = cols.iter().sum();
            let grey = [0x80, 0x80, 0x80];
            let ops_border = |ops: &mut Vec<Op>| {
                ops.push(Op::Line { x1: x0, y1: top, x2: x0 + total_w, y2: top, width: 0.5, color: grey });
                ops.push(Op::Line { x1: x0, y1: top + height, x2: x0 + total_w, y2: top + height, width: 0.5, color: grey });
            };
            ops_border(self.page_ops());
            for (x, w, lines) in cells {
                let ops = self.page_ops();
                ops.push(Op::Line { x1: x0 + x, y1: top, x2: x0 + x, y2: top + height, width: 0.5, color: grey });
                ops.push(Op::Line { x1: x0 + x + w, y1: top, x2: x0 + x + w, y2: top + height, width: 0.5, color: grey });
                let mut y = top + CELL_PAD;
                for line in lines {
                    let baseline = y + line.ascent;
                    for (lx, frag) in line.frags {
                        let ops = self.page_ops();
                        if frag.underline {
                            let uy = baseline + frag.size * 0.12;
                            ops.push(Op::Line { x1: x0 + x + CELL_PAD + lx, y1: uy, x2: x0 + x + CELL_PAD + lx + frag.width, y2: uy, width: frag.size * 0.05, color: frag.color });
                        }
                        if !frag.glyphs.is_empty() {
                            ops.push(Op::Text { x: x0 + x + CELL_PAD + lx, y: baseline - frag.rise, frag });
                        }
                    }
                    y += line.height;
                }
            }
            self.y = top + height;
        }
        self.y += 6.0;
    }

    fn blocks(&mut self, blocks: &[Block]) {
        let (x0, width) = (self.left, self.width);
        for block in blocks {
            match block {
                Block::Para(p) => self.para(p, x0, width),
                Block::Table(t) => self.table(t, x0, width),
            }
        }
    }

    /// Header and footer on every page, with its number.
    fn decorate(&mut self) {
        let count = self.pages.len();
        for page in 0..count {
            for (blocks, is_header) in [(&self.doc.header, true), (&self.doc.footer, false)] {
                if blocks.is_empty() {
                    continue;
                }
                let mut lines = Vec::new();
                for p in flatten(blocks) {
                    lines.extend(self.lines(&p.runs, self.width, 0.0, 0.0, p.align, 1.0, Some(page + 1)));
                }
                let total: f32 = lines.iter().map(|l| l.height).sum();
                let mut y = if is_header {
                    (self.top - total - 6.0).max(18.0).min(self.top * 0.5)
                } else {
                    (self.bottom + 6.0).max(self.page_h - self.doc.page.bottom * 72.0 * 0.5 - total)
                };
                for line in lines {
                    let baseline = y + line.ascent;
                    for (x, frag) in line.frags {
                        if !frag.glyphs.is_empty() {
                            self.pages[page].push(Op::Text { x: self.left + x, y: baseline - frag.rise, frag });
                        }
                    }
                    y += line.height;
                }
            }
        }
    }
}

/// Paragraphs of some blocks, with tables read row by row.
fn flatten(blocks: &[Block]) -> Vec<Para> {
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
                        for p in flatten(&cell.blocks) {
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

fn compress(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = enc.write_all(data);
    enc.finish().unwrap_or_default()
}

/// A PDF text string: UTF-16 with a byte order mark, in hex.
fn pdf_text(s: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in s.encode_utf16() {
        out += &format!("{unit:04X}");
    }
    out.push('>');
    out
}

struct Objects {
    bodies: Vec<Vec<u8>>,
}

impl Objects {
    fn reserve(&mut self) -> usize {
        self.bodies.push(Vec::new());
        self.bodies.len()
    }

    fn set(&mut self, id: usize, body: impl Into<Vec<u8>>) {
        self.bodies[id - 1] = body.into();
    }

    fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        let packed = compress(data);
        let mut body = format!("<< {dict} /Length {} /Filter /FlateDecode >>\nstream\n", packed.len()).into_bytes();
        body.extend_from_slice(&packed);
        body.extend_from_slice(b"\nendstream");
        self.add(body)
    }
}

fn to_unicode(text: &BTreeMap<u16, char>) -> String {
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &char)> = text.iter().collect();
    for chunk in entries.chunks(100) {
        cmap += &format!("{} beginbfchar\n", chunk.len());
        for (g, c) in chunk {
            let mut buf = [0u16; 2];
            let hex: String = c.encode_utf16(&mut buf).iter().map(|u| format!("{u:04X}")).collect();
            cmap += &format!("<{g:04X}> <{hex}>\n");
        }
        cmap += "endbfchar\n";
    }
    cmap += "endcmap\nCMapName currentdict /CIDFont defineresource pop\nend\nend\n";
    cmap
}

pub fn write(doc: &TextDoc) -> Result<Vec<u8>, String> {
    let page = &doc.page;
    let mut layout = Layout {
        doc,
        fonts: Fonts::default(),
        page_w: page.width * 72.0,
        page_h: page.height * 72.0,
        left: page.left * 72.0,
        top: page.top * 72.0,
        bottom: page.height * 72.0 - page.bottom * 72.0,
        width: page.text_width() * 72.0,
        pages: Vec::new(),
        y: 0.0,
        page_number: 0,
    };
    if layout.fonts.primary(&Style::default()).is_none() {
        return Err("No usable font was found in the Windows Fonts folder.".into());
    }
    layout.new_page();
    layout.blocks(&doc.body);
    if !doc.notes.is_empty() {
        layout.y += 18.0;
        let heading = Para {
            runs: vec![Run::Text("Notes".into(), Style { bold: true, ..Default::default() })],
            line_spacing: 1.0,
            space_after: 6.0,
            ..Default::default()
        };
        layout.para(&heading, layout.left, layout.width);
        for (i, note) in doc.notes.iter().enumerate() {
            for (j, mut p) in flatten(&note.blocks).into_iter().enumerate() {
                if j == 0 {
                    let style = Style { size: Some(10.0), ..Default::default() };
                    p.runs.insert(0, Run::Text(format!("{}. ", i + 1), style));
                }
                for run in &mut p.runs {
                    if let Run::Text(_, s) = run {
                        s.size = Some(s.size.unwrap_or(DEFAULT_SIZE).min(10.0));
                    }
                }
                p.page_break_before = false;
                layout.para(&p, layout.left, layout.width);
            }
        }
    }
    layout.decorate();

    // Serialise.
    let mut objs = Objects { bodies: Vec::new() };
    let catalog = objs.reserve();
    let pages_id = objs.reserve();
    // Fonts first, so pages can name them.
    let mut font_ids = Vec::new();
    for (i, used) in layout.fonts.loaded.iter().enumerate() {
        if used.used.is_empty() {
            font_ids.push(0);
            continue;
        }
        let f = &used.font;
        let scale = 1000.0 / f.units_per_em as f32;
        let tag: String = (0..6).map(|k| (b'A' + ((i * 7 + k * 3) % 26) as u8) as char).collect();
        let name = format!("{tag}+{}", f.postscript_name);
        let file = f.subset(&used.used);
        let file_id = objs.stream(&format!("/Length1 {}", file.len()), &file);
        let flags = 32 | if f.italic_angle != 0.0 { 64 } else { 0 };
        let descriptor = objs.add(format!(
            "<< /Type /FontDescriptor /FontName /{name} /Flags {flags} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {file_id} 0 R >>",
            (f.bbox[0] as f32 * scale) as i32,
            (f.bbox[1] as f32 * scale) as i32,
            (f.bbox[2] as f32 * scale) as i32,
            (f.bbox[3] as f32 * scale) as i32,
            f.italic_angle,
            (f.ascent as f32 * scale) as i32,
            (f.descent as f32 * scale) as i32,
            (f.cap_height as f32 * scale) as i32,
        ));
        let widths: String = used
            .used
            .iter()
            .map(|g| format!("{g} [{}]", (f.advance(*g) as f32 * scale).round() as i32))
            .collect::<Vec<_>>()
            .join(" ");
        let cid = objs.add(format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor} 0 R /W [{widths}] /CIDToGIDMap /Identity >>"
        ));
        let unicode = objs.stream("", to_unicode(&used.text).as_bytes());
        font_ids.push(objs.add(format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {unicode} 0 R >>"
        )));
    }
    let font_dict: String = font_ids
        .iter()
        .enumerate()
        .filter(|(_, id)| **id != 0)
        .map(|(i, id)| format!("/F{i} {id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");

    let mut kids = Vec::new();
    let h = layout.page_h;
    for ops in &layout.pages {
        let mut c = String::new();
        for op in ops {
            match op {
                Op::Rect { x, y, w, h: rh, fill } => {
                    if let Some(f) = fill {
                        c += &format!("{} rg {:.2} {:.2} {:.2} {:.2} re f\n", rgb(*f), x, h - y - rh, w, rh);
                    }
                }
                Op::Line { x1, y1, x2, y2, width, color } => {
                    c += &format!("{} RG {:.2} w {:.2} {:.2} m {:.2} {:.2} l S\n", rgb(*color), width, x1, h - y1, x2, h - y2);
                }
                Op::Text { x, y, frag } => {
                    let hex: String = frag.glyphs.iter().map(|g| format!("{g:04X}")).collect();
                    c += &format!(
                        "BT /F{} {:.2} Tf {} rg {:.2} {:.2} Td <{hex}> Tj ET\n",
                        frag.font,
                        frag.size,
                        rgb(frag.color),
                        x,
                        h - y
                    );
                }
            }
        }
        let content = objs.stream("", c.as_bytes());
        kids.push(objs.add(format!(
            "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << {font_dict} >> >> /Contents {content} 0 R >>",
            layout.page_w, layout.page_h
        )));
    }
    let kid_refs: String = kids.iter().map(|k| format!("{k} 0 R")).collect::<Vec<_>>().join(" ");
    objs.set(pages_id, format!("<< /Type /Pages /Kids [{kid_refs}] /Count {} >>", kids.len()));
    objs.set(catalog, format!("<< /Type /Catalog /Pages {pages_id} 0 R >>"));
    let mut info = String::from("<< /Producer (Legacy Document Converter)");
    if let Some(t) = &doc.meta.title {
        info += &format!(" /Title {}", pdf_text(t));
    }
    if let Some(a) = &doc.meta.author {
        info += &format!(" /Author {}", pdf_text(a));
    }
    info += " >>";
    let info_id = objs.add(info);

    let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.bodies.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root {catalog} 0 R /Info {info_id} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.bodies.len() + 1
        )
        .as_bytes(),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_fonts_map_to_windows_families() {
        assert_eq!(family_of(Some("Courier 10cpi")), Family::Mono);
        assert_eq!(family_of(Some("Helvetica-Narrow")), Family::Sans);
        assert_eq!(family_of(Some("Times Roman")), Family::Serif);
        assert_eq!(family_of(None), Family::Serif);
    }

    #[test]
    fn writes_a_pdf_with_pages_fonts_and_an_xref() {
        if load_system("times.ttf").is_none() {
            return;
        }
        let pdf = write(&super::super::tests::sample_doc()).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.7"));
        assert!(text.trim_end().ends_with("%%EOF"));
        assert_eq!(text.matches("/Type /Page ").count(), 2, "the page break starts page two");
        assert!(text.contains("/Subtype /Type0"));
        assert!(text.contains("/FontFile2"));
        // Every object the xref points at starts where it says.
        let xref_at: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        let xref = String::from_utf8(pdf[xref_at..].to_vec()).unwrap();
        let mut objects = 0;
        for (i, line) in xref.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let off: usize = line[..10].parse().unwrap();
            assert!(pdf[off..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
            objects += 1;
        }
        assert!(objects > 10);
    }
}
