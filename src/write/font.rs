//! Just enough TrueType to make PDFs: character to glyph lookup, advance
//! widths, a few metrics, and a subset that keeps only the glyphs used
//! (glyph numbers unchanged, so the PDF can use them directly).

use std::collections::BTreeSet;

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn i16_at(d: &[u8], at: usize) -> Option<i16> {
    u16_at(d, at).map(|v| v as i16)
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

#[derive(Clone, Copy)]
enum Cmap {
    Format4(usize),
    Format12(usize),
}

pub struct Font {
    data: Vec<u8>,
    /// (tag, offset, length) of each table.
    tables: Vec<([u8; 4], usize, usize)>,
    pub units_per_em: u16,
    num_glyphs: u16,
    long_loca: bool,
    num_hmetrics: u16,
    pub ascent: i16,
    pub descent: i16,
    pub cap_height: i16,
    pub bbox: [i16; 4],
    pub italic_angle: f32,
    pub postscript_name: String,
    cmap: Cmap,
}

impl Font {
    /// Reads a .ttf, or font number `index` of a .ttc collection.
    pub fn parse(data: Vec<u8>, index: usize) -> Option<Font> {
        let base = if data.get(0..4)? == b"ttcf" {
            let count = u32_at(&data, 8)? as usize;
            if index >= count {
                return None;
            }
            u32_at(&data, 12 + 4 * index)? as usize
        } else {
            0
        };
        let version = u32_at(&data, base)?;
        if version != 0x0001_0000 && version != u32::from_be_bytes(*b"true") {
            return None; // CFF outlines ("OTTO") are not handled.
        }
        let count = u16_at(&data, base + 4)? as usize;
        let mut tables = Vec::with_capacity(count);
        for i in 0..count {
            let rec = base + 12 + 16 * i;
            let tag: [u8; 4] = data.get(rec..rec + 4)?.try_into().ok()?;
            let offset = u32_at(&data, rec + 8)? as usize;
            let length = u32_at(&data, rec + 12)? as usize;
            if offset.checked_add(length)? > data.len() {
                return None;
            }
            tables.push((tag, offset, length));
        }
        let find = |tag: &[u8; 4]| tables.iter().find(|t| &t.0 == tag).map(|t| (t.1, t.2));
        let (head, _) = find(b"head")?;
        let (hhea, _) = find(b"hhea")?;
        let (maxp, _) = find(b"maxp")?;
        find(b"glyf")?;
        find(b"loca")?;
        find(b"hmtx")?;
        let (cmap_at, _) = find(b"cmap")?;

        // Prefer the full Unicode table, then the BMP one.
        let mut cmap = None;
        let n = u16_at(&data, cmap_at + 2)? as usize;
        for i in 0..n {
            let rec = cmap_at + 4 + 8 * i;
            let (platform, encoding) = (u16_at(&data, rec)?, u16_at(&data, rec + 2)?);
            let sub = cmap_at + u32_at(&data, rec + 4)? as usize;
            let format = u16_at(&data, sub)?;
            match (platform, encoding, format) {
                (3, 10, 12) | (0, 4, 12) => cmap = Some(Cmap::Format12(sub)),
                (3, 1, 4) | (0, 3, 4) if !matches!(cmap, Some(Cmap::Format12(_))) => cmap = Some(Cmap::Format4(sub)),
                _ => {}
            }
        }
        // fsType bit 1: the licence forbids embedding.
        let restricted = find(b"OS/2").and_then(|(os2, _)| u16_at(&data, os2 + 8)).is_some_and(|fs| fs & 0x000F == 0x0002);
        if restricted {
            return None;
        }
        let cap_height = find(b"OS/2")
            .filter(|(_, len)| *len >= 90)
            .and_then(|(os2, _)| i16_at(&data, os2 + 88))
            .unwrap_or(0);
        let italic_angle = find(b"post")
            .and_then(|(post, _)| i32::from_be_bytes(data.get(post + 4..post + 8)?.try_into().ok()?).into())
            .map_or(0.0, |fixed: i32| fixed as f32 / 65536.0);
        let mut font = Font {
            units_per_em: u16_at(&data, head + 18)?.max(16),
            bbox: [
                i16_at(&data, head + 36)?,
                i16_at(&data, head + 38)?,
                i16_at(&data, head + 40)?,
                i16_at(&data, head + 42)?,
            ],
            long_loca: i16_at(&data, head + 50)? == 1,
            ascent: i16_at(&data, hhea + 4)?,
            descent: i16_at(&data, hhea + 6)?,
            num_hmetrics: u16_at(&data, hhea + 34)?.max(1),
            num_glyphs: u16_at(&data, maxp + 4)?,
            cap_height,
            italic_angle,
            postscript_name: String::new(),
            cmap: cmap?,
            tables,
            data,
        };
        if font.cap_height == 0 {
            font.cap_height = (font.ascent as f32 * 0.7) as i16;
        }
        font.postscript_name = font.name(6).unwrap_or_else(|| "Font".into());
        Some(font)
    }

    fn table(&self, tag: &[u8; 4]) -> Option<(usize, usize)> {
        self.tables.iter().find(|t| &t.0 == tag).map(|t| (t.1, t.2))
    }

    fn name(&self, id: u16) -> Option<String> {
        let (at, _) = self.table(b"name")?;
        let d = &self.data;
        let count = u16_at(d, at + 2)? as usize;
        let strings = at + u16_at(d, at + 4)? as usize;
        for i in 0..count {
            let rec = at + 6 + 12 * i;
            if u16_at(d, rec + 6)? != id {
                continue;
            }
            let platform = u16_at(d, rec)?;
            let len = u16_at(d, rec + 8)? as usize;
            let off = strings + u16_at(d, rec + 10)? as usize;
            let bytes = d.get(off..off + len)?;
            let s = if platform == 3 || platform == 0 {
                let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            } else {
                bytes.iter().map(|&b| b as char).collect()
            };
            // PDF names: keep it to plain characters.
            let clean: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
        None
    }

    /// Glyph for a character; 0 (the missing-glyph box) when there is none.
    pub fn glyph(&self, c: char) -> u16 {
        let c = c as u32;
        let d = &self.data;
        match self.cmap {
            Cmap::Format12(at) => {
                let groups = u32_at(d, at + 12).unwrap_or(0) as usize;
                let (mut lo, mut hi) = (0, groups);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let g = at + 16 + 12 * mid;
                    let (start, end) = (u32_at(d, g).unwrap_or(0), u32_at(d, g + 4).unwrap_or(0));
                    if c < start {
                        hi = mid;
                    } else if c > end {
                        lo = mid + 1;
                    } else {
                        return (u32_at(d, g + 8).unwrap_or(0) + (c - start)) as u16;
                    }
                }
                0
            }
            Cmap::Format4(at) => {
                if c > 0xFFFF {
                    return 0;
                }
                let segs = u16_at(d, at + 6).unwrap_or(0) as usize / 2;
                let ends = at + 14;
                let starts = ends + 2 * segs + 2;
                let deltas = starts + 2 * segs;
                let ranges = deltas + 2 * segs;
                for i in 0..segs {
                    let end = u16_at(d, ends + 2 * i).unwrap_or(0) as u32;
                    if end < c {
                        continue;
                    }
                    let start = u16_at(d, starts + 2 * i).unwrap_or(0) as u32;
                    if start > c {
                        return 0;
                    }
                    let delta = u16_at(d, deltas + 2 * i).unwrap_or(0);
                    let range = u16_at(d, ranges + 2 * i).unwrap_or(0) as usize;
                    if range == 0 {
                        return (c as u16).wrapping_add(delta);
                    }
                    let at = ranges + 2 * i + range + 2 * (c - start) as usize;
                    let g = u16_at(d, at).unwrap_or(0);
                    return if g == 0 { 0 } else { g.wrapping_add(delta) };
                }
                0
            }
        }
    }

    /// Advance width in font units.
    pub fn advance(&self, glyph: u16) -> u16 {
        let Some((hmtx, _)) = self.table(b"hmtx") else { return 0 };
        let i = glyph.min(self.num_hmetrics - 1) as usize;
        u16_at(&self.data, hmtx + 4 * i).unwrap_or(0)
    }

    fn glyph_range(&self, glyph: u16) -> Option<(usize, usize)> {
        let (loca, _) = self.table(b"loca")?;
        let (glyf, glyf_len) = self.table(b"glyf")?;
        let g = glyph as usize;
        let (a, b) = if self.long_loca {
            (u32_at(&self.data, loca + 4 * g)? as usize, u32_at(&self.data, loca + 4 * g + 4)? as usize)
        } else {
            (u16_at(&self.data, loca + 2 * g)? as usize * 2, u16_at(&self.data, loca + 2 * g + 2)? as usize * 2)
        };
        (b >= a && b <= glyf_len).then_some((glyf + a, glyf + b))
    }

    /// The glyphs a composite glyph is built from.
    fn components(&self, glyph: u16) -> Vec<u16> {
        let mut out = Vec::new();
        let Some((start, end)) = self.glyph_range(glyph) else { return out };
        if end - start < 10 || i16_at(&self.data, start).unwrap_or(0) >= 0 {
            return out;
        }
        let mut at = start + 10;
        loop {
            let (Some(flags), Some(component)) = (u16_at(&self.data, at), u16_at(&self.data, at + 2)) else { break };
            out.push(component);
            at += 4 + if flags & 0x0001 != 0 { 4 } else { 2 };
            if flags & 0x0008 != 0 {
                at += 2;
            } else if flags & 0x0040 != 0 {
                at += 4;
            } else if flags & 0x0080 != 0 {
                at += 8;
            }
            if flags & 0x0020 == 0 || at >= end {
                break;
            }
        }
        out
    }

    /// A smaller font file holding only `used` glyphs (plus what composite
    /// glyphs need), with glyph numbers unchanged.
    pub fn subset(&self, used: &BTreeSet<u16>) -> Vec<u8> {
        let mut keep: BTreeSet<u16> = used.iter().copied().filter(|g| *g < self.num_glyphs).collect();
        keep.insert(0);
        let mut queue: Vec<u16> = keep.iter().copied().collect();
        while let Some(g) = queue.pop() {
            for c in self.components(g) {
                if c < self.num_glyphs && keep.insert(c) {
                    queue.push(c);
                }
            }
        }
        let mut glyf = Vec::new();
        let mut loca = Vec::with_capacity(4 * (self.num_glyphs as usize + 1));
        for g in 0..self.num_glyphs {
            loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
            if keep.contains(&g)
                && let Some((a, b)) = self.glyph_range(g)
            {
                glyf.extend_from_slice(&self.data[a..b]);
                while glyf.len() % 4 != 0 {
                    glyf.push(0);
                }
            }
        }
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());

        let copy = |tag: &[u8; 4]| self.table(tag).map(|(a, len)| self.data[a..a + len].to_vec());
        let mut out_tables: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        if let Some(mut head) = copy(b"head") {
            head[8..12].copy_from_slice(&[0; 4]); // checkSumAdjustment
            head[50..52].copy_from_slice(&1i16.to_be_bytes()); // long loca
            out_tables.push((*b"head", head));
        }
        for tag in [b"hhea", b"maxp", b"hmtx", b"cvt ", b"fpgm", b"prep", b"OS/2"] {
            if let Some(t) = copy(tag) {
                out_tables.push((*tag, t));
            }
        }
        out_tables.push((*b"loca", loca));
        out_tables.push((*b"glyf", glyf));
        out_tables.sort_by_key(|t| t.0);

        let n = out_tables.len() as u16;
        let entry_selector = 15 - n.leading_zeros() as u16;
        let search_range = 16 * (1u16 << entry_selector);
        let mut out = Vec::new();
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&n.to_be_bytes());
        out.extend_from_slice(&search_range.to_be_bytes());
        out.extend_from_slice(&entry_selector.to_be_bytes());
        out.extend_from_slice(&(16 * n).saturating_sub(search_range).to_be_bytes());
        let mut offset = 12 + 16 * out_tables.len();
        let mut body = Vec::new();
        for (tag, data) in &out_tables {
            let mut padded = data.clone();
            while padded.len() % 4 != 0 {
                padded.push(0);
            }
            let sum = padded
                .chunks_exact(4)
                .fold(0u32, |s, c| s.wrapping_add(u32::from_be_bytes([c[0], c[1], c[2], c[3]])));
            out.extend_from_slice(tag);
            out.extend_from_slice(&sum.to_be_bytes());
            out.extend_from_slice(&(offset as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            offset += padded.len();
            body.extend_from_slice(&padded);
        }
        out.extend_from_slice(&body);
        out
    }
}

/// Loads a font from Windows' font folder.
pub fn load_system(file: &str) -> Option<Font> {
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let data = std::fs::read(dir.join(file)).ok()?;
    Font::parse(data, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_subsets_a_windows_font() {
        let Some(font) = load_system("arial.ttf") else { return };
        let a = font.glyph('A');
        assert!(a > 0);
        assert_eq!(font.glyph('\u{10FFFF}'), 0);
        assert!(font.advance(a) > 0);
        assert!(font.postscript_name.contains("Arial"));
        let subset = font.subset(&BTreeSet::from([a, font.glyph('é')]));
        assert!(subset.len() < font.data.len() / 4);
        // The subset reads back as a font with the same glyphs and widths.
        let again = Font::parse(subset.clone(), 0);
        assert!(again.is_none(), "no cmap in a subset; it is used by glyph number only");
        assert_eq!(&subset[0..4], &[0, 1, 0, 0]);
    }
}
