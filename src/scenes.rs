//! Made-up documents for the Store screenshots. Every name, figure and
//! sentence here is invented.

use crate::model::*;

fn style(bold: bool, italic: bool, size: f32) -> Style {
    Style { bold, italic, size: Some(size), font: Some("Times New Roman".into()), ..Default::default() }
}

fn para(runs: Vec<Run>) -> Para {
    Para { runs, line_spacing: 1.0, space_after: 8.0, ..Default::default() }
}

fn text(t: &str) -> Run {
    Run::Text(t.into(), style(false, false, 12.0))
}

pub fn letter() -> TextDoc {
    let mut heading = para(vec![Run::Text("Harbourside Rowing Club".into(), style(true, false, 18.0))]);
    heading.align = Align::Center;
    heading.space_after = 2.0;
    let mut address = para(vec![Run::Text("The Boathouse, Quay Lane, Porthallow".into(), style(false, true, 11.0))]);
    address.align = Align::Center;
    address.space_after = 18.0;
    let mut date = para(vec![text("14 June 1994")]);
    date.align = Align::Right;
    let cell = |t: &str, bold: bool, align: Align| Cell {
        blocks: vec![Block::Para(Para { runs: vec![Run::Text(t.into(), style(bold, false, 12.0))], line_spacing: 1.0, align, ..Default::default() })],
        col_span: 1,
        row_span: 1,
        covered: false,
    };
    let table = Table {
        columns: vec![3.0, 1.2],
        rows: vec![
            vec![cell("Membership", true, Align::Left), cell("Per year", true, Align::Right)],
            vec![cell("Full rowing member", false, Align::Left), cell("\u{a3}85.00", false, Align::Right)],
            vec![cell("Junior (under 18)", false, Align::Left), cell("\u{a3}30.00", false, Align::Right)],
            vec![cell("Boat storage, single scull", false, Align::Left), cell("\u{a3}40.00", false, Align::Right)],
        ],
    };
    TextDoc {
        meta: Meta { title: Some("Offer letter".into()), ..Default::default() },
        page: Page::default(),
        header: vec![],
        footer: vec![],
        body: vec![
            Block::Para(heading),
            Block::Para(address),
            Block::Para(date),
            Block::Para(para(vec![text("Dear Ms Hendry,")])),
            Block::Para(para(vec![
                text("Thank you for coming to the open evening. The committee is "),
                Run::Text("delighted".into(), style(false, true, 12.0)),
                text(" to offer you a place in the novice squad starting on "),
                Run::Text("Saturday 2 July".into(), style(true, false, 12.0)),
                text(", with outings at 8 o'clock each weekend."),
            ])),
            Block::Para(para(vec![text("This season's fees are set out below. They are payable to the club treasurer by the end of July.")])),
            Block::Table(table),
            Block::Para(para(vec![text("Please bring flat shoes, a warm top and a change of clothes to your first outing.")])),
            Block::Para(para(vec![text("Yours sincerely,")])),
            Block::Para(Para { runs: vec![Run::Text("Margaret Penrose".into(), style(true, false, 12.0))], line_spacing: 1.0, ..Default::default() }),
            Block::Para(Para { runs: vec![Run::Text("Club secretary".into(), style(false, true, 12.0))], line_spacing: 1.0, ..Default::default() }),
        ],
        notes: vec![],
    }
}

pub fn newsletter() -> TextDoc {
    let mut title = para(vec![Run::Text("Spring Newsletter".into(), style(true, false, 20.0))]);
    title.heading = Some(1);
    title.space_after = 4.0;
    let mut sub = para(vec![Run::Text("Issue 41 \u{2013} April 1996".into(), style(false, true, 12.0))]);
    sub.space_after = 14.0;
    let h2 = |t: &str| {
        let mut p = para(vec![Run::Text(t.into(), style(true, false, 14.0))]);
        p.heading = Some(2);
        p.space_after = 4.0;
        p
    };
    let item = |n: u32, t: &str| {
        let mut p = para(vec![text(t)]);
        p.space_after = 3.0;
        p.list = Some(ListItem {
            ordered: true,
            level: 1,
            label: format!("{n}."),
            format: "1".into(),
            prefix: String::new(),
            suffix: ".".into(),
            number: n,
        });
        p
    };
    TextDoc {
        meta: Meta { title: Some("Spring Newsletter".into()), ..Default::default() },
        page: Page::default(),
        header: vec![],
        footer: vec![],
        body: vec![
            Block::Para(title),
            Block::Para(sub),
            Block::Para(h2("From the captain")),
            Block::Para(para(vec![
                text("What a winter. The river rose higher than anyone can remember, and the new pontoon"),
                Run::NoteRef(0),
                text(" held firm through every tide. Thank you to the twelve members who turned out at dawn to lash it down."),
            ])),
            Block::Para(h2("Dates for the diary")),
            Block::Para(item(1, "Spring clean of the boathouse \u{2013} Saturday 20 April")),
            Block::Para(item(2, "Novice taster mornings \u{2013} every Sunday in May")),
            Block::Para(item(3, "Harbour regatta \u{2013} Saturday 15 June")),
            Block::Para(h2("Boat news")),
            Block::Para(para(vec![
                text("The coxed four "),
                Run::Text("Kittiwake".into(), style(false, true, 12.0)),
                text(" is back from repair with a new fin and freshly varnished oars. Please book her in the logbook as usual."),
            ])),
        ],
        notes: vec![Note {
            kind: NoteKind::Footnote,
            blocks: vec![Block::Para(Para { runs: vec![text("Paid for by the 1995 sponsored row.")], line_spacing: 1.0, ..Default::default() })],
        }],
    }
}

fn cell(row: u32, col: u32, value: Value, format: NumFormat, bold: bool) -> SheetCell {
    SheetCell { row, col, value, formula: None, format, bold, italic: false, align: None }
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

pub fn budget() -> Workbook {
    let money = NumFormat::Currency { symbol: "\u{a3}".into(), decimals: 2 };
    let months = ["Item", "January", "February", "March", "April", "Total"];
    let items: [(&str, [f64; 4]); 9] = [
        ("Seed potatoes", [0.0, 12.40, 6.20, 0.0]),
        ("Onion sets", [0.0, 3.85, 0.0, 0.0]),
        ("Compost", [18.00, 0.0, 18.00, 9.00]),
        ("Netting", [0.0, 0.0, 7.99, 0.0]),
        ("Water butt", [0.0, 24.50, 0.0, 0.0]),
        ("Plot rent", [22.00, 0.0, 0.0, 0.0]),
        ("Canes and twine", [0.0, 0.0, 4.60, 2.30]),
        ("Slug pellets", [0.0, 0.0, 0.0, 3.25]),
        ("Tool repairs", [6.50, 0.0, 0.0, 0.0]),
    ];
    let mut cells = Vec::new();
    for (c, m) in months.iter().enumerate() {
        cells.push(cell(0, c as u32, t(m), NumFormat::General, true));
    }
    for (r, (name, values)) in items.iter().enumerate() {
        let row = r as u32 + 1;
        cells.push(cell(row, 0, t(name), NumFormat::General, false));
        for (c, v) in values.iter().enumerate() {
            if *v != 0.0 {
                cells.push(cell(row, c as u32 + 1, Value::Number(*v), money.clone(), false));
            }
        }
        let mut total = cell(row, 5, Value::Number(values.iter().sum()), money.clone(), false);
        total.formula = Some(format!("SUM(B{0}:E{0})", row + 1));
        cells.push(total);
    }
    let last = items.len() as u32 + 1;
    cells.push(cell(last, 0, t("Total"), NumFormat::General, true));
    for c in 1..=5 {
        let sum: f64 = items.iter().map(|(_, v)| if c <= 4 { v[c - 1] } else { v.iter().sum() }).sum();
        let mut total = cell(last, c as u32, Value::Number(sum), money.clone(), true);
        total.formula = Some(format!("SUM({0}2:{0}{1})", column_name(c as u32), last));
        cells.push(total);
    }
    Workbook {
        meta: Meta::default(),
        sheets: vec![Sheet { name: "1996".into(), columns: vec![110.0, 68.0, 68.0, 68.0, 68.0, 68.0], row_heights: vec![], cells }],
    }
}

pub fn regatta() -> Workbook {
    let crews = [
        ("Harbourside A", "Men's coxed four", 412.6, 1),
        ("Porthallow Gig Club", "Men's coxed four", 418.2, 2),
        ("St Mawes RC", "Men's coxed four", 425.9, 3),
        ("Harbourside B", "Mixed double", 455.1, 1),
        ("Falmouth Juniors", "Mixed double", 461.7, 2),
        ("Helford Scullers", "Single scull", 498.3, 1),
        ("Harbourside C", "Single scull", 503.8, 2),
        ("Penryn Amateur RC", "Women's quad", 431.0, 1),
        ("Harbourside D", "Women's quad", 436.4, 2),
        ("Mylor Rowing", "Women's quad", 447.9, 3),
    ];
    let mut cells = Vec::new();
    for (c, h) in ["Crew", "Event", "Time", "Place", "Behind winner"].iter().enumerate() {
        cells.push(cell(0, c as u32, t(h), NumFormat::General, true));
    }
    let mut best = std::collections::HashMap::new();
    for (_, event, secs, _) in crews {
        let e = best.entry(event).or_insert(f64::MAX);
        *e = f64::min(*e, secs);
    }
    for (i, (crew, event, secs, place)) in crews.iter().enumerate() {
        let r = i as u32 + 1;
        cells.push(cell(r, 0, t(crew), NumFormat::General, false));
        cells.push(cell(r, 1, t(event), NumFormat::General, false));
        let mm = (secs / 60.0).floor();
        cells.push(cell(r, 2, t(&format!("{}:{:04.1}", mm, secs - mm * 60.0)), NumFormat::General, false));
        cells.push(cell(r, 3, Value::Number(*place as f64), NumFormat::General, false));
        let behind = secs - best[event];
        let mut b = cell(r, 4, Value::Number(behind), NumFormat::Fixed { decimals: 1, grouping: false }, false);
        b.formula = Some(format!("C{}-MIN(C2:C11)", r + 1));
        cells.push(b);
    }
    let entries = Sheet {
        name: "Entries".into(),
        columns: vec![130.0, 110.0],
        row_heights: vec![],
        cells: vec![cell(0, 0, t("Entries closed 1 June 1995"), NumFormat::General, true)],
    };
    Workbook {
        meta: Meta::default(),
        sheets: vec![
            entries,
            Sheet { name: "Results".into(), columns: vec![130.0, 120.0, 60.0, 50.0, 90.0], row_heights: vec![], cells },
            Sheet { name: "Trophies".into(), ..Default::default() },
        ],
    }
}

#[cfg(test)]
mod tests {
    /// Writes the made-up documents in every format to target/scenes, to
    /// look at the writers' tables, lists and notes.
    #[test]
    #[ignore]
    fn write_scene_documents() {
        use crate::write::{SheetFormat, TextFormat, write};
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("scenes");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, doc) in [("letter", super::letter()), ("newsletter", super::newsletter())] {
            let doc = crate::model::Document::Text(doc);
            for f in TextFormat::ALL {
                for out in write(&doc, f, SheetFormat::Xlsx).unwrap() {
                    std::fs::write(dir.join(format!("{name}.{}", out.extension)), out.bytes).unwrap();
                }
            }
        }
    }
}
