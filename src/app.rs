//! The window: a list of files on the left, the converted document's
//! preview on the right, and the output choices with the one Convert
//! button under the preview. Reading and converting run on background
//! threads (each file is read by a child process, see `convert.rs`).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Rect, Sense, pos2, vec2};

use crate::convert::{self, Destination, Problem, Source};
use crate::engine::{Detected, Kind, Program, Reader};
use crate::i18n::{Lang, Strings, fill};
use crate::model::Document;
use crate::shots::Shots;
use crate::theme::{self, Icon, Palette};
use crate::write::{SheetFormat, TextFormat};

const WIDTH: f32 = 1060.0;
const HEIGHT: f32 = 660.0;
/// How many scenes screenshot mode captures (see `show_scene`).
const SHOT_SCENES: usize = 4;
/// The app's Microsoft Store ID, for the "Rate it on the Store" line (src/rate.rs).
const STORE_ID: &str = "XP9KJP95ZX2ZKZ";
const ROW_HEIGHT: f32 = 52.0;

/// The app's own icon for the title bar and taskbar, drawn by
/// `assets/make-icon.ps1`. Without it the window shows egui's logo.
fn window_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

pub fn run(args: Vec<String>) -> eframe::Result<()> {
    // A child copy started to read one file (see convert::parse_in_child).
    if args.first().map(String::as_str) == Some("--parse") {
        let code = convert::run_parse_child(args.get(1).map_or("", String::as_str));
        std::process::exit(code);
    }
    let viewport = egui::ViewportBuilder::default()
        .with_title("Legacy Document Converter - WPD, WPS, 123")
        .with_inner_size([WIDTH, HEIGHT])
        .with_min_inner_size([900.0, 600.0])
        .with_icon(window_icon());
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Legacy Document Converter - WPD, WPS, 123",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&args, &cc.egui_ctx)))),
    )
}

#[derive(Clone, Debug)]
enum Check {
    Pending,
    Ok(Detected),
    Bad(Problem),
}

#[derive(Clone, Debug)]
enum Status {
    Ready,
    Queued,
    Converting,
    Done(Vec<PathBuf>),
    Failed(Problem),
    /// Over the free batch size.
    Skipped,
}

#[derive(Clone)]
enum Preview {
    None,
    Loading,
    Ready(Arc<Document>),
    Failed(Problem),
}

struct Row {
    id: u64,
    source: Source,
    size: u64,
    check: Check,
    status: Status,
    preview: Preview,
    password: String,
    sheet: usize,
}

impl Row {
    fn name(&self) -> String {
        self.source.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn detected(&self) -> Option<Detected> {
        match &self.check {
            Check::Ok(d) => Some(*d),
            _ => None,
        }
    }

    /// Ready to go into a batch.
    fn convertible(&self) -> bool {
        match &self.check {
            Check::Ok(d) => {
                (!d.needs_password || !self.password.is_empty())
                    && matches!(self.status, Status::Ready | Status::Failed(_) | Status::Skipped)
                    && !matches!(self.preview, Preview::Failed(_))
            }
            _ => false,
        }
    }
}

enum Msg {
    Checked(u64, u64, Result<Detected, Problem>),
    Loaded(u64, Result<Arc<Document>, Problem>),
    Started(u64),
    Finished(u64, Result<Vec<PathBuf>, Problem>),
    RunOver,
}

struct RunState {
    total: usize,
    finished: usize,
    cancel: Arc<AtomicBool>,
}

struct Summary {
    converted: usize,
    failed: usize,
    folder: Option<PathBuf>,
}

/// What to do after drawing a frame.
enum Action {
    AddFiles,
    AddFolder,
    Clear,
    Select(u64),
    Remove(u64),
    Convert,
    Cancel,
    OpenFolder(PathBuf),
    ChooseFolder,
    UsePassword(u64),
    ShowSheet(u64, usize),
}

/// What kind of file a row is, in words.
fn kind_label(d: &Detected, t: &Strings) -> String {
    let (template, noun) = match d.kind {
        Kind::Text => (t.kind_document, t.noun_document),
        Kind::Spreadsheet => (t.kind_spreadsheet, t.noun_spreadsheet),
        Kind::Database => (t.kind_database, t.noun_database),
    };
    match (d.reader, d.program) {
        (Reader::WordPerfect, _) => fill(t.kind_document, &[("p", "WordPerfect")]),
        (_, Program::Lotus) => fill(t.kind_spreadsheet, &[("p", "Lotus 1-2-3")]),
        (_, Program::QuattroPro) => fill(t.kind_spreadsheet, &[("p", "Quattro Pro")]),
        (_, Program::Other) => noun.to_owned(),
        (_, program) => fill(template, &[("p", program.label())]),
    }
}

pub fn file_size(bytes: u64, t: &Strings) -> String {
    if bytes < 1024 {
        fill(t.n_bytes, &[("n", &bytes.to_string())])
    } else if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// "Convert 3 files".
pub fn convert_label(n: usize, t: &Strings) -> String {
    match n {
        0 => t.convert.into(),
        1 => t.convert_one.into(),
        n => fill(t.convert_n, &[("n", &n.to_string())]),
    }
}

/// The line under a finished run.
pub fn summary_line(converted: usize, failed: usize, t: &Strings) -> String {
    let done = fill(t.summary_converted, &[("n", &converted.to_string())]);
    let bad = fill(t.summary_failed, &[("n", &failed.to_string())]);
    match (converted, failed) {
        (0, 0) => t.summary_nothing.into(),
        (_, 0) => done,
        (0, _) => bad,
        _ => format!("{done} {bad}"),
    }
}

pub struct App {
    settings: crate::settings::Settings,
    version: String,
    shots: Option<Shots>,
    feedback: crate::feedback::Feedback,
    /// The "Rate it on the Store" line (src/rate.rs).
    rate: crate::rate::RatePrompt,
    rows: Vec<Row>,
    selected: Option<u64>,
    next_id: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    run: Option<RunState>,
    summary: Option<Summary>,
    lang: Lang,
    t: &'static Strings,
    licensed: bool,
    show_unlock: bool,
    key_input: String,
}

impl App {
    fn new(args: &[String], ctx: &egui::Context) -> Self {
        theme::apply(ctx);
        // For checking both looks without changing Windows' setting.
        if let Some(theme) = crate::shots::theme_from_args(args) {
            ctx.set_theme(theme);
        }
        let shots = Shots::from_args(args);
        let (tx, rx) = channel();
        let settings = crate::settings::load();
        // Store screenshots are in English; otherwise follow the saved choice, then Windows.
        let lang = if shots.is_some() { crate::shots::lang_from_args(args).unwrap_or(Lang::En) } else { settings.language.unwrap_or_else(Lang::system) };
        theme::install_fonts(ctx, &[lang, Lang::system()]);
        let licensed = crate::license::verify(&settings.license_key).is_some();
        let mut app = Self {
            settings,
            version: crate::update::current_version(),
            shots,
            feedback: { let mut f = crate::feedback::Feedback::default(); f.set_texts(lang.feedback_texts()); f },
            rate: Default::default(),
            rows: Vec::new(),
            selected: None,
            next_id: 1,
            tx,
            rx,
            run: None,
            summary: None,
            lang,
            t: lang.strings(),
            licensed,
            show_unlock: false,
            key_input: String::new(),
        };
        if app.shots.is_some() {
            // Screenshots show the app as a new user first sees it.
            ctx.set_pixels_per_point(1.0);
            app.settings = crate::settings::Settings::default();
            app.version = env!("CARGO_PKG_VERSION").to_owned();
            app.licensed = false;
        } else {
            // Files dropped on the exe or passed on the command line.
            let paths: Vec<PathBuf> = args.iter().filter(|a| !a.starts_with("--")).map(PathBuf::from).collect();
            if !paths.is_empty() {
                app.add_paths(&paths, ctx);
            }
        }
        app
    }

    /// Saves settings, except in screenshot mode.
    fn save(&self) {
        if self.shots.is_none() {
            crate::settings::save(&self.settings);
        }
    }

    fn set_language(&mut self, lang: Lang, ctx: &egui::Context) {
        self.feedback.set_texts(lang.feedback_texts());
        self.lang = lang;
        self.t = lang.strings();
        theme::install_fonts(ctx, &[lang, Lang::system()]);
        self.settings.language = Some(lang);
        self.save();
    }

    fn destination(&self) -> Destination {
        match (&self.settings.out_dir, self.settings.use_out_dir) {
            (Some(dir), true) => Destination::Folder(dir.clone()),
            _ => Destination::BesideOriginals,
        }
    }

    fn row(&mut self, id: u64) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.id == id)
    }

    fn add_paths(&mut self, paths: &[PathBuf], ctx: &egui::Context) {
        let sources = convert::collect(paths);
        let mut new = Vec::new();
        for source in sources {
            if self.rows.iter().any(|r| r.source.path == source.path) {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            new.push((id, source.path.clone()));
            self.rows.push(Row {
                id,
                source,
                size: 0,
                check: Check::Pending,
                status: Status::Ready,
                preview: Preview::None,
                password: String::new(),
                sheet: 0,
            });
        }
        if self.selected.is_none() {
            self.selected = new.first().map(|(id, _)| *id);
        }
        self.summary = None;
        if new.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for (id, path) in new {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let result = convert::read_file(&path).and_then(|data| convert::identify(&data));
                let _ = tx.send(Msg::Checked(id, size, result));
                ctx.request_repaint();
            }
        });
    }

    fn load_preview(&mut self, id: u64, ctx: &egui::Context) {
        let Some(row) = self.row(id) else { return };
        let Some(detected) = row.detected() else { return };
        if detected.needs_password && row.password.is_empty() {
            row.preview = Preview::Failed(Problem::PasswordProtected);
            return;
        }
        row.preview = Preview::Loading;
        let path = row.source.path.clone();
        let password = (!row.password.is_empty()).then(|| row.password.clone());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = convert::load(&path, password.as_deref()).map(|(_, doc)| Arc::new(doc));
            let _ = tx.send(Msg::Loaded(id, result));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Checked(id, size, result) => {
                    if let Some(row) = self.row(id) {
                        row.size = size;
                        row.check = match result {
                            Ok(d) => Check::Ok(d),
                            Err(p) => Check::Bad(p),
                        };
                    }
                }
                Msg::Loaded(id, result) => {
                    if let Some(row) = self.row(id) {
                        row.preview = match result {
                            Ok(doc) => Preview::Ready(doc),
                            Err(p) => Preview::Failed(p),
                        };
                    }
                }
                Msg::Started(id) => {
                    if let Some(row) = self.row(id) {
                        row.status = Status::Converting;
                    }
                }
                Msg::Finished(id, result) => {
                    if let Some(row) = self.row(id) {
                        row.status = match result {
                            Ok(files) => Status::Done(files),
                            Err(p) => Status::Failed(p),
                        };
                    }
                    if let Some(run) = &mut self.run {
                        run.finished += 1;
                    }
                }
                Msg::RunOver => self.finish_run(),
            }
        }
        // Read the selected file for the preview once it is recognised.
        if let Some(id) = self.selected
            && let Some(row) = self.rows.iter().find(|r| r.id == id)
            && matches!(row.check, Check::Ok(_))
            && matches!(row.preview, Preview::None)
            && self.shots.is_none()
        {
            self.load_preview(id, ctx);
        }
    }

    fn finish_run(&mut self) {
        let Some(run) = self.run.take() else { return };
        let cancelled = run.cancel.load(Ordering::Relaxed);
        let mut converted = 0;
        let mut failed = 0;
        let mut folder = None;
        for row in &mut self.rows {
            match &row.status {
                Status::Done(files) => {
                    converted += 1;
                    if folder.is_none() {
                        folder = files.first().and_then(|f| f.parent()).map(PathBuf::from);
                    }
                }
                Status::Failed(_) => failed += 1,
                Status::Queued if cancelled => row.status = Status::Ready,
                _ => {}
            }
        }
        if let Destination::Folder(dir) = self.destination() {
            folder = Some(dir);
        }
        self.summary = Some(Summary { converted, failed, folder });
        // A clean run is a good moment for the Store line; any failure hides it.
        if failed == 0 && converted > 0 && !cancelled {
            if self.rate.good_moment(&mut self.settings.rate, &self.version, STORE_ID) {
                self.save();
            }
        } else if failed > 0 {
            self.rate.bad_moment();
        }
    }

    fn start_run(&mut self, ctx: &egui::Context) {
        if self.run.is_some() {
            return;
        }
        let ids: Vec<u64> = self.rows.iter().filter(|r| r.convertible()).map(|r| r.id).collect();
        if ids.is_empty() {
            return;
        }
        // Free: one file at a time always; batches up to the free size.
        let allowed = if ids.len() == 1 { 1 } else { crate::license::batch_allowance(ids.len(), self.licensed) };
        let mut queue = VecDeque::new();
        for (i, id) in ids.iter().enumerate() {
            let Some(row) = self.row(*id) else { continue };
            if i >= allowed {
                row.status = Status::Skipped;
                continue;
            }
            row.status = Status::Queued;
            let doc = match &row.preview {
                Preview::Ready(doc) => Some(doc.clone()),
                _ => None,
            };
            let password = (!row.password.is_empty()).then(|| row.password.clone());
            queue.push_back((*id, row.source.clone(), doc, password));
        }
        let total = queue.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.run = Some(RunState { total, finished: 0, cancel: cancel.clone() });
        self.summary = None;
        let queue = Arc::new(Mutex::new(queue));
        let dest = self.destination();
        let (text, sheets) = (self.settings.text_format, self.settings.sheet_format);
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4).min(total);
        let remaining = Arc::new(Mutex::new(workers));
        for _ in 0..workers {
            let (queue, cancel, tx, ctx, dest, remaining) =
                (queue.clone(), cancel.clone(), self.tx.clone(), ctx.clone(), dest.clone(), remaining.clone());
            std::thread::spawn(move || {
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let Some((id, source, doc, password)) = queue.lock().ok().and_then(|mut q| q.pop_front()) else { break };
                    let _ = tx.send(Msg::Started(id));
                    ctx.request_repaint();
                    let result = match doc {
                        Some(doc) => convert::save(&doc, &source, &dest, text, sheets),
                        None => convert::convert(&source, &dest, text, sheets, password.as_deref()),
                    };
                    let _ = tx.send(Msg::Finished(id, result));
                    ctx.request_repaint();
                }
                if let Ok(mut left) = remaining.lock() {
                    *left -= 1;
                    if *left == 0 {
                        let _ = tx.send(Msg::RunOver);
                        ctx.request_repaint();
                    }
                }
            });
        }
    }

    /// Converted files go stale when the choices change.
    fn choices_changed(&mut self) {
        for row in &mut self.rows {
            if matches!(row.status, Status::Done(_) | Status::Skipped) {
                row.status = Status::Ready;
            }
        }
        self.summary = None;
        self.save();
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::AddFiles => {
                if let Some(files) = rfd::FileDialog::new()
                    .add_filter(self.t.filter_old, convert::EXTENSIONS)
                    .add_filter(self.t.filter_all, &["*"])
                    .pick_files()
                {
                    self.add_paths(&files, ctx);
                }
            }
            Action::AddFolder => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.add_paths(&[folder], ctx);
                }
            }
            Action::Clear => {
                if self.run.is_none() {
                    self.rows.clear();
                    self.selected = None;
                    self.summary = None;
                }
            }
            Action::Select(id) => self.selected = Some(id),
            Action::Remove(id) => {
                let converting = self.rows.iter().any(|r| r.id == id && matches!(r.status, Status::Queued | Status::Converting));
                if !converting {
                    let index = self.rows.iter().position(|r| r.id == id);
                    self.rows.retain(|r| r.id != id);
                    if self.selected == Some(id) {
                        self.selected = index.and_then(|i| self.rows.get(i).or(self.rows.last())).map(|r| r.id);
                    }
                }
            }
            Action::Convert => self.start_run(ctx),
            Action::Cancel => {
                if let Some(run) = &self.run {
                    run.cancel.store(true, Ordering::Relaxed);
                }
            }
            Action::OpenFolder(dir) => {
                let _ = std::process::Command::new("explorer").arg(dir).spawn();
            }
            Action::ChooseFolder => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(dir) = &self.settings.out_dir {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(dir) = dialog.pick_folder() {
                    self.settings.out_dir = Some(dir);
                    self.settings.use_out_dir = true;
                    self.choices_changed();
                }
            }
            Action::UsePassword(id) => {
                if let Some(row) = self.row(id) {
                    row.preview = Preview::None;
                    if matches!(row.status, Status::Failed(_)) {
                        row.status = Status::Ready;
                    }
                }
                self.load_preview(id, ctx);
            }
            Action::ShowSheet(id, sheet) => {
                if let Some(row) = self.row(id) {
                    row.sheet = sheet;
                }
            }
        }
    }

    // ------------------------------------------------------------- scenes

    /// Puts the app into made-up state number `scene` (0-based) for a Store
    /// screenshot. Fill the window with believable content; start nothing
    /// real.
    fn show_scene(&mut self, scene: usize) {
        use crate::engine::{Kind as K, Program as P, Reader as R};
        let det = |reader, kind, program| Detected { reader, kind, program, needs_password: false };
        let wp = det(R::WordPerfect, K::Text, P::WordPerfect);
        let works = det(R::Works, K::Text, P::Works);
        let lotus = det(R::Works, K::Spreadsheet, P::Lotus);
        let quattro = det(R::Works, K::Spreadsheet, P::QuattroPro);
        let works_db = det(R::Works, K::Database, P::Works);
        let files: [(&str, Detected, u64); 10] = [
            ("Offer letter - Hendry.wpd", wp, 14_336),
            ("Club newsletter spring 1996.wpd", wp, 41_220),
            ("Allotment budget.wk4", lotus, 9_870),
            ("Minutes 12 March.wps", works, 18_944),
            ("Membership list.wdb", works_db, 22_016),
            ("Fees and subs 1997.wb2", quattro, 12_380),
            ("Boathouse repairs.wk1", lotus, 6_144),
            ("Volunteer rota.wps", works, 7_680),
            ("Regatta results 1995.qpw", quattro, 30_720),
            ("Thank-you letter.wp5", wp, 8_192),
        ];
        self.rows.clear();
        for (i, (name, d, size)) in files.iter().enumerate() {
            let sub = PathBuf::from("Club archive").join(if d.kind == K::Text { "Letters" } else { "Accounts" });
            self.rows.push(Row {
                id: i as u64 + 1,
                source: Source { path: PathBuf::from("D:\\Floppies").join(&sub).join(name), sub_dir: sub },
                size: *size,
                check: Check::Ok(*d),
                status: Status::Ready,
                preview: Preview::None,
                password: String::new(),
                sheet: 0,
            });
        }
        self.settings.text_format = TextFormat::Docx;
        self.settings.sheet_format = SheetFormat::Xlsx;
        self.settings.use_out_dir = true;
        self.settings.out_dir = Some(PathBuf::from("C:\\Users\\Sam\\Documents\\Club archive (converted)"));
        self.run = None;
        self.summary = None;
        let done = |name: &str, ext: &str| {
            Status::Done(vec![PathBuf::from(format!(
                "C:\\Users\\Sam\\Documents\\Club archive (converted)\\{}.{ext}",
                name.rsplit_once('.').map_or(name, |(s, _)| s)
            ))])
        };
        match scene {
            0 => {
                self.rows[0].preview = Preview::Ready(Arc::new(Document::Text(crate::scenes::letter())));
                self.selected = Some(1);
            }
            1 => {
                for i in 0..4 {
                    let ext = if self.rows[i].detected().is_some_and(|d| d.kind == K::Text) { "docx" } else { "xlsx" };
                    let name = self.rows[i].name();
                    self.rows[i].status = done(&name, ext);
                }
                self.rows[4].status = Status::Converting;
                self.rows[5].status = Status::Converting;
                for row in &mut self.rows[6..] {
                    row.status = Status::Queued;
                }
                self.rows[2].preview = Preview::Ready(Arc::new(Document::Sheets(crate::scenes::budget())));
                self.selected = Some(3);
                self.run = Some(RunState { total: 10, finished: 4, cancel: Arc::new(AtomicBool::new(false)) });
            }
            2 => {
                self.rows.truncate(9);
                for i in 0..9 {
                    let ext = if self.rows[i].detected().is_some_and(|d| d.kind == K::Text) { "pdf" } else { "xlsx" };
                    let name = self.rows[i].name();
                    self.rows[i].status = done(&name, ext);
                }
                self.rows[7].check = Check::Ok(Detected { needs_password: true, ..works });
                self.rows[7].status = Status::Failed(Problem::PasswordProtected);
                self.rows[1].preview = Preview::Ready(Arc::new(Document::Text(crate::scenes::newsletter())));
                self.selected = Some(2);
                self.settings.text_format = TextFormat::Pdf;
                self.summary = Some(Summary {
                    converted: 8,
                    failed: 1,
                    folder: self.settings.out_dir.clone(),
                });
            }
            _ => {
                self.rows[8].preview = Preview::Ready(Arc::new(Document::Sheets(crate::scenes::regatta())));
                self.rows[8].sheet = 1;
                self.selected = Some(9);
            }
        }
    }

    // ----------------------------------------------------------------- UI

    fn main_ui(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();
        self.keyboard(&ctx, &mut actions);

        let full = ui.available_rect_before_wrap();
        let left_w = (full.width() * 0.41).clamp(340.0, 460.0);
        let left = Rect::from_min_size(full.min, vec2(left_w, full.height()));
        let right = Rect::from_min_max(pos2(left.right() + 12.0, full.top()), full.max);

        ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| self.files_card(ui, p, &mut actions));
        let options_h = 226.0;
        let preview = Rect::from_min_max(right.min, pos2(right.right(), right.bottom() - options_h - 12.0));
        let options = Rect::from_min_max(pos2(right.left(), right.bottom() - options_h), right.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(preview), |ui| self.preview_card(ui, p, &mut actions));
        ui.scope_builder(egui::UiBuilder::new().max_rect(options), |ui| self.options_card(ui, p, &mut actions));
        ui.advance_cursor_after_rect(full);

        self.drop_target(&ctx, full, p);
        for action in actions {
            self.apply(action, &ctx);
        }
        if self.show_unlock {
            self.unlock_window(&ctx, p);
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let (open, enter, esc, up, down, delete) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::O),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Delete),
            )
        });
        if open {
            actions.push(Action::AddFiles);
        }
        if enter && self.run.is_none() {
            actions.push(Action::Convert);
        }
        if esc && self.run.is_some() {
            actions.push(Action::Cancel);
        }
        let index = self.selected.and_then(|id| self.rows.iter().position(|r| r.id == id));
        if up && let Some(i) = index.filter(|i| *i > 0) {
            actions.push(Action::Select(self.rows[i - 1].id));
        }
        if down && let Some(i) = index.filter(|i| i + 1 < self.rows.len()) {
            actions.push(Action::Select(self.rows[i + 1].id));
        }
        if delete && let Some(id) = self.selected {
            actions.push(Action::Remove(id));
        }
    }

    fn drop_target(&mut self, ctx: &egui::Context, area: Rect, p: Palette) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            self.add_paths(&dropped, ctx);
        }
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            painter.rect_filled(area.expand(4.0), theme::CARD_RADIUS, p.bg.gamma_multiply(0.85));
            painter.rect_stroke(area.expand(4.0), theme::CARD_RADIUS, egui::Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
            theme::paint_diskette(&painter, area.center() - vec2(0.0, 30.0), 64.0, p);
            let g = painter.layout_no_wrap(self.t.drop_overlay.into(), theme::title(), p.text);
            painter.galley(area.center() + vec2(-g.size().x / 2.0, 16.0), g, p.text);
        }
    }

    fn files_card(&mut self, ui: &mut egui::Ui, p: Palette, actions: &mut Vec<Action>) {
        let height = ui.available_height();
        let t = self.t;
        theme::card(p).show(ui, |ui| {
            ui.set_min_height(height - 26.0);
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::section_label(ui, t.files, p);
                if !self.rows.is_empty() {
                    ui.label(egui::RichText::new(self.rows.len().to_string()).font(theme::small()).color(p.muted));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let busy = self.run.is_some();
                    if !self.rows.is_empty() && !busy && theme::accent_link(ui, t.clear, p).clicked() {
                        actions.push(Action::Clear);
                    }
                });
            });
            // Own row: in a long language the two buttons do not fit beside the label.
            ui.horizontal_wrapped(|ui| {
                if theme::icon_label_button(ui, Icon::Plus, t.add_files, p)
                    .on_hover_text("Ctrl+O")
                    .clicked()
                {
                    actions.push(Action::AddFiles);
                }
                if theme::icon_label_button(ui, Icon::Folder, t.add_folder, p).clicked() {
                    actions.push(Action::AddFolder);
                }
            });
            ui.add_space(4.0);
            if self.rows.is_empty() {
                self.empty_state(ui, p);
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for row in &self.rows {
                    self.file_row(ui, row, p, actions);
                }
            });
        });
    }

    fn empty_state(&self, ui: &mut egui::Ui, p: Palette) {
        let rect = ui.available_rect_before_wrap();
        let centre = rect.center() - vec2(0.0, 40.0);
        theme::paint_diskette(ui.painter(), centre, 76.0, p);
        let title = ui.painter().layout_no_wrap(self.t.drop_title.into(), egui::FontId::new(16.0, theme::semibold()), p.text);
        ui.painter().galley(centre + vec2(-title.size().x / 2.0, 58.0), title, p.text);
        let lines = [self.t.drop_line1, self.t.drop_line2];
        for (i, line) in lines.iter().enumerate() {
            let g = ui.painter().layout_no_wrap((*line).into(), theme::body(), p.muted);
            ui.painter().galley(centre + vec2(-g.size().x / 2.0, 86.0 + 20.0 * i as f32), g, p.muted);
        }
        ui.allocate_rect(rect, Sense::hover());
    }

    fn file_row(&self, ui: &mut egui::Ui, row: &Row, p: Palette, actions: &mut Vec<Action>) {
        let t = self.t;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
        let selected = self.selected == Some(row.id);
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, theme::CONTROL_RADIUS, p.accent_soft);
        } else if response.hovered() {
            painter.rect_filled(rect, theme::CONTROL_RADIUS, p.hover);
        }
        // Icon tile.
        let tile = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(32.0, 32.0));
        let soft = if selected { p.surface } else { p.accent_soft };
        let (icon, fg, bg) = match (&row.check, &row.status) {
            (Check::Bad(_), _) | (_, Status::Failed(Problem::NotSupported(_) | Problem::Damaged | Problem::ReaderStopped)) => {
                (Icon::Warning, p.error, p.error_soft)
            }
            (Check::Ok(d), _) if d.needs_password => (Icon::Lock, p.warn, p.warn_soft),
            (Check::Ok(d), _) if !d.kind.is_text() => (Icon::Sheet, p.accent_text, soft),
            _ => (Icon::Document, p.accent_text, soft),
        };
        painter.rect_filled(tile, 8, bg);
        theme::paint_icon(painter, tile.center(), icon, fg);

        // Status pill on the right.
        let pill = match (&row.check, &row.status) {
            (Check::Pending, _) => Some((t.st_checking, p.muted, p.track)),
            (Check::Bad(_), _) => Some((t.st_cant_read, p.error, p.error_soft)),
            (_, Status::Queued) => Some((t.st_waiting, p.muted, p.track)),
            (_, Status::Converting) => Some((t.st_converting, p.accent_text, p.accent_soft)),
            (_, Status::Done(_)) => Some((t.st_done, p.success, p.success_soft)),
            (_, Status::Failed(Problem::PasswordProtected | Problem::WrongPassword)) => Some((t.st_password, p.warn, p.warn_soft)),
            (_, Status::Failed(_)) => Some((t.st_failed, p.error, p.error_soft)),
            (_, Status::Skipped) => Some((t.st_not_in_batch, p.warn, p.warn_soft)),
            (Check::Ok(d), Status::Ready) if d.needs_password && row.password.is_empty() => Some((t.st_password, p.warn, p.warn_soft)),
            _ => None,
        };
        let mut right = rect.right() - 10.0;
        let show_remove = response.hovered() && !matches!(row.status, Status::Queued | Status::Converting);
        if show_remove {
            let close = Rect::from_center_size(pos2(right - 12.0, rect.center().y), vec2(24.0, 24.0));
            let r = ui.interact(close, ui.id().with(("remove", row.id)), Sense::click());
            if r.hovered() {
                painter.circle_filled(close.center(), 12.0, p.track);
            }
            theme::paint_icon(painter, close.center(), Icon::Close, if r.hovered() { p.text } else { p.muted });
            if r.on_hover_text(t.remove_hint).clicked() {
                actions.push(Action::Remove(row.id));
            }
            right -= 30.0;
        } else if let Some((text, fg, bg)) = pill {
            let font = egui::FontId::new(12.0, theme::semibold());
            let g = painter.layout_no_wrap(text.into(), font, fg);
            let done = matches!(row.status, Status::Done(_));
            let extra = if done { 18.0 } else { 0.0 };
            let pr = Rect::from_min_size(
                pos2(right - g.size().x - 20.0 - extra, rect.center().y - 12.0),
                vec2(g.size().x + 20.0 + extra, 24.0),
            );
            painter.rect_filled(pr, 12, bg);
            if done {
                theme::paint_icon(painter, pos2(pr.left() + 15.0, pr.center().y), Icon::Check, fg);
            }
            painter.galley(pos2(pr.left() + 10.0 + extra, pr.center().y - g.size().y / 2.0), g, fg);
            right = pr.left() - 8.0;
        }

        // Name and detail line.
        let text_left = tile.right() + 12.0;
        let width = (right - text_left).max(40.0);
        let name = theme::truncated(painter, &row.name(), egui::FontId::new(14.5, theme::semibold()), p.text, width);
        painter.galley(pos2(text_left, rect.top() + 8.0), name, p.text);
        let (detail, color) = match (&row.check, &row.status) {
            (Check::Pending, _) => (t.detail_checking.to_owned(), p.muted),
            (Check::Bad(problem), _) => (problem.message(t), p.error),
            (_, Status::Failed(problem)) => (problem.message(t), if matches!(problem, Problem::PasswordProtected) { p.warn } else { p.error }),
            (_, Status::Skipped) => (fill(t.detail_skipped, &[("n", &crate::license::FREE_BATCH.to_string())]), p.warn),
            (_, Status::Done(files)) => {
                let names: Vec<String> = files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
                (fill(t.saved_as, &[("names", &names.join(", "))]), p.muted)
            }
            (Check::Ok(d), _) => {
                let mut s = format!("{} \u{00B7} {}", kind_label(d, t), file_size(row.size, t));
                if !row.source.sub_dir.as_os_str().is_empty() {
                    s = format!("{} \u{00B7} {}", row.source.sub_dir.display(), s);
                }
                (s, p.muted)
            }
        };
        let detail = theme::truncated(painter, &detail, theme::small(), color, width);
        painter.galley(pos2(text_left, rect.top() + 29.0), detail, color);

        if response.clicked() {
            actions.push(Action::Select(row.id));
        }
    }

    fn preview_card(&mut self, ui: &mut egui::Ui, p: Palette, actions: &mut Vec<Action>) {
        let height = ui.available_height();
        let t = self.t;
        let Some(index) = self.selected.and_then(|id| self.rows.iter().position(|r| r.id == id)) else {
            theme::card(p).show(ui, |ui| {
                ui.set_min_height(height - 26.0);
                ui.set_width(ui.available_width());
                theme::section_label(ui, t.preview, p);
                ui.add_space(6.0);
                ui.label(egui::RichText::new(t.preview_empty).color(p.muted));
            });
            return;
        };
        theme::card(p).show(ui, |ui| {
            ui.set_min_height(height - 26.0);
            ui.set_width(ui.available_width());
            let row = &mut self.rows[index];
            ui.horizontal(|ui| {
                theme::section_label(ui, t.preview, p);
                if let Some(d) = row.detected() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::pill(ui, &kind_label(&d, t), p.accent_text, p.accent_soft);
                    });
                }
            });
            let title = theme::truncated(ui.painter(), &row.name(), theme::title(), p.text, ui.available_width());
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), title.size().y), Sense::hover());
            ui.painter().galley(rect.min, title, p.text);
            ui.add_space(6.0);
            let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(sep, 0, p.border);
            ui.add_space(8.0);
            match (row.check.clone(), row.preview.clone()) {
                (Check::Pending, _) | (_, Preview::Loading) => {
                    ui.label(egui::RichText::new(t.reading).color(p.muted));
                    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width().min(260.0), 6.0), Sense::hover());
                    theme::progress_track(ui.painter(), bar, None, ui.input(|i| i.time), p);
                    ui.ctx().request_repaint();
                }
                (Check::Bad(problem), _) | (_, Preview::Failed(problem)) => {

                    let password = matches!(problem, Problem::PasswordProtected | Problem::WrongPassword);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                        let (icon, color) = if password { (Icon::Lock, p.warn) } else { (Icon::Warning, p.error) };
                        theme::paint_icon(ui.painter(), r.center(), icon, color);
                        ui.label(egui::RichText::new(problem.message(t)).color(p.text));
                    });
                    if password {
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(t.password_prompt).color(p.muted));
                        ui.horizontal(|ui| {
                            let edit = egui::TextEdit::singleline(&mut row.password)
                                .password(true)
                                .hint_text(t.password_hint)
                                .desired_width(220.0)
                                .min_size(vec2(0.0, theme::CONTROL_HEIGHT));
                            let r = ui.add(edit);
                            let submit = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (ui.add(theme::secondary_button(p, t.open)).clicked() || submit) && !row.password.is_empty() {
                                actions.push(Action::UsePassword(row.id));
                            }
                        });
                    } else if matches!(problem, Problem::NotSupported(_)) {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(t.not_supported_hint)
                                .font(theme::small())
                                .color(p.muted),
                        );
                    }
                }
                (_, Preview::Ready(doc)) => match doc.as_ref() {
                    Document::Text(text) => crate::preview::text(ui, text, p, t),
                    Document::Sheets(book) => {
                        if let Some(sheet) = crate::preview::sheets(ui, book, row.sheet, p, t) {
                            actions.push(Action::ShowSheet(row.id, sheet));
                        }
                    }
                },
                (_, Preview::None) => {}
            }
        });
    }

    fn options_card(&mut self, ui: &mut egui::Ui, p: Palette, actions: &mut Vec<Action>) {
        let height = ui.available_height();
        let t = self.t;
        theme::card(p).show(ui, |ui| {
            ui.set_min_height(height - 26.0);
            ui.set_width(ui.available_width());
            let busy = self.run.is_some();
            let label_w = 128.0;
            let field = |ui: &mut egui::Ui, text: &str| {
                let (r, _) = ui.allocate_exact_size(vec2(label_w, theme::CONTROL_HEIGHT), Sense::hover());
                let g = ui.painter().layout_no_wrap(text.into(), theme::body(), p.text);
                ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, p.text);
            };
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    field(ui, t.documents_to);
                    let labels: Vec<&str> = TextFormat::ALL.iter().map(|f| f.label()).collect();
                    let current = TextFormat::ALL.iter().position(|f| *f == self.settings.text_format).unwrap_or(0);
                    if let Some(i) = theme::segmented(ui, egui::Id::new("text-format"), &labels, current, p) {
                        self.settings.text_format = TextFormat::ALL[i];
                        self.choices_changed();
                    }
                });
                ui.horizontal(|ui| {
                    field(ui, t.spreadsheets_to);
                    let labels: Vec<&str> = SheetFormat::ALL.iter().map(|f| f.label()).collect();
                    let current = SheetFormat::ALL.iter().position(|f| *f == self.settings.sheet_format).unwrap_or(0);
                    let w = ui.available_width();
                    ui.scope(|ui| {
                        ui.set_max_width(w * 0.4);
                        if let Some(i) = theme::segmented(ui, egui::Id::new("sheet-format"), &labels, current, p) {
                            self.settings.sheet_format = SheetFormat::ALL[i];
                            self.choices_changed();
                        }
                    });
                });
                ui.horizontal(|ui| {
                    field(ui, t.save);
                    let w = ui.available_width();
                    let current = usize::from(self.settings.use_out_dir && self.settings.out_dir.is_some());
                    ui.scope(|ui| {
                        ui.set_max_width(w * 0.62);
                        if let Some(i) = theme::segmented(ui, egui::Id::new("dest"), &[t.next_to_originals, t.in_one_folder], current, p) {
                            if i == 1 && self.settings.out_dir.is_none() {
                                actions.push(Action::ChooseFolder);
                            } else {
                                self.settings.use_out_dir = i == 1;
                                self.choices_changed();
                            }
                        }
                    });
                    if current == 1 && theme::accent_link(ui, t.change_folder, p).clicked() {
                        actions.push(Action::ChooseFolder);
                    }
                });
            });
            // Where the files go, in words.
            let hint = match (&self.settings.out_dir, self.settings.use_out_dir) {
                (Some(dir), true) => fill(t.hint_into, &[("dir", &dir.display().to_string())]),
                _ => t.hint_beside.into(),
            };
            ui.horizontal(|ui| {
                ui.add_space(label_w + 8.0);
                let g = theme::truncated(ui.painter(), &hint, theme::small(), p.muted, ui.available_width());
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                ui.painter().galley(r.min, g, p.muted);
            });
            if crate::license::paid_tier_enabled() && !self.licensed {
                ui.horizontal(|ui| {
                    ui.add_space(label_w + 8.0);
                    ui.label(
                        egui::RichText::new(fill(t.free_batch, &[("n", &crate::license::FREE_BATCH.to_string())]))
                        .font(theme::small())
                        .color(p.muted),
                    );
                    if theme::accent_link(ui, t.unlock, p).clicked() {
                        self.show_unlock = true;
                    }
                });
            }
            ui.add_space(4.0);
            self.action_row(ui, p, actions);
        });
    }

    fn action_row(&mut self, ui: &mut egui::Ui, p: Palette, actions: &mut Vec<Action>) {
        let count = self.rows.iter().filter(|r| r.convertible()).count();
        let t = self.t;
        ui.horizontal(|ui| {
            let button_w = 220.0;
            let status_w = ui.available_width() - button_w - 8.0;
            ui.allocate_ui_with_layout(vec2(status_w, theme::PRIMARY_HEIGHT), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_size(vec2(status_w, theme::PRIMARY_HEIGHT));
                if let Some(run) = &self.run {
                    ui.vertical(|ui| {
                        let text = fill(t.converting_x_of_y, &[("a", &(run.finished + 1).min(run.total).to_string()), ("b", &run.total.to_string())]);
                        ui.label(egui::RichText::new(text).color(p.text));
                        let (bar, _) = ui.allocate_exact_size(vec2(status_w - 8.0, 6.0), Sense::hover());
                        theme::progress_track(ui.painter(), bar, Some(run.finished as f32 / run.total.max(1) as f32), 0.0, p);
                    });
                } else if let Some(summary) = &self.summary {
                    let (icon, color) = if summary.failed == 0 { (Icon::Check, p.success) } else { (Icon::Warning, p.warn) };
                    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    theme::paint_icon(ui.painter(), r.center(), icon, color);
                    // Wrapped, with the link beneath, so a long translation
                    // never runs under the button.
                    ui.vertical(|ui| {
                        ui.set_width((status_w - 26.0).max(80.0));
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(folder) = &summary.folder
                                && summary.converted > 0
                                && theme::accent_link(ui, t.open_folder, p).clicked()
                            {
                                actions.push(Action::OpenFolder(folder.clone()));
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                let text = summary_line(summary.converted, summary.failed, t);
                                ui.add(egui::Label::new(egui::RichText::new(&text).color(p.text)).truncate())
                                    .on_hover_text(text);
                            });
                        });
                    });
                }
            });
            if self.run.is_some() {
                if ui
                    .add(theme::secondary_button(p, t.cancel).min_size(vec2(button_w, theme::PRIMARY_HEIGHT)))
                    .on_hover_text("Esc")
                    .clicked()
                {
                    actions.push(Action::Cancel);
                }
            } else {
                let enabled = count > 0;
                let r = ui.add_enabled(enabled, theme::primary_button(p, convert_label(count, t), enabled, button_w));
                if r.on_hover_text("Enter").clicked() {
                    actions.push(Action::Convert);
                }
            }
        });
        let busy = self.run.is_some();
        if self.rate.show(ui, &mut self.settings.rate, STORE_ID, Some(self.lang.code()), busy) {
            self.save();
        }
    }

    fn unlock_window(&mut self, ctx: &egui::Context, p: Palette) {
        let mut open = true;
        let t = self.t;
        egui::Window::new(t.unlock_title)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(t.paste_key).color(p.text));
                ui.add(egui::TextEdit::singleline(&mut self.key_input).desired_width(320.0).hint_text("LDC1..."));
                ui.horizontal(|ui| {
                    if ui.add(theme::secondary_button(p, t.use_key)).clicked()
                        && crate::license::verify(&self.key_input).is_some()
                    {
                        self.settings.license_key = self.key_input.trim().to_owned();
                        self.licensed = true;
                        self.show_unlock = false;
                        self.save();
                    }
                    if theme::accent_link(ui, t.buy_key, p).clicked() {
                        let _ = std::process::Command::new("explorer").arg(crate::license::BUY_URL).spawn();
                    }
                });
            });
        if !open {
            self.show_unlock = false;
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let t = self.t;
        ui.horizontal(|ui| {
            let mut auto_update = self.settings.auto_update;
            let label = egui::RichText::new(t.auto_update).font(theme::small()).color(p.muted);
            if theme::checkbox(ui, &mut auto_update, label)
                .on_hover_text(t.auto_update_hint)
                .changed()
            {
                self.settings.auto_update = auto_update;
                self.save();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("v{}", self.version))
                        .font(theme::small())
                        .color(p.muted),
                );
                ui.add_space(8.0);
                self.feedback.link(ui);
                ui.add_space(8.0);
                let mut chosen = self.lang;
                egui::ComboBox::from_id_salt("language")
                    .selected_text(egui::RichText::new(self.lang.name()).font(theme::small()))
                    .show_ui(ui, |ui| {
                        for lang in Lang::ALL {
                            ui.selectable_value(&mut chosen, lang, lang.name());
                        }
                    })
                    .response
                    .on_hover_text(t.language);
                if chosen != self.lang {
                    self.set_language(chosen, ui.ctx());
                }
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui_root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui_root.ctx().clone();
        if let Some(scene) = self.shots.as_mut().and_then(|shots| shots.drive(&ctx, SHOT_SCENES)) {
            self.show_scene(scene);
        }
        self.receive(&ctx);
        let p = theme::palette(&ctx);
        egui::Panel::bottom("footer")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(16, 8)))
            .show(ui_root, |ui| self.footer(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::same(16)))
            .show(ui_root, |ui| self.main_ui(ui));
        self.feedback.show(&ctx, &self.version, self.shots.is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_counts_and_sizes() {
        let t = Lang::En.strings();
        assert_eq!(convert_label(0, t), "Convert");
        assert_eq!(convert_label(1, t), "Convert 1 file");
        assert_eq!(convert_label(12, t), "Convert 12 files");
        assert_eq!(file_size(900, t), "900 bytes");
        assert_eq!(file_size(14_336, t), "14 KB");
        assert_eq!(file_size(3 * 1024 * 1024 + 200_000, t), "3.2 MB");
        assert_eq!(summary_line(1, 0, t), "1 converted.");
        assert_eq!(summary_line(8, 1, t), "8 converted. 1 could not be converted.");
        assert_eq!(summary_line(0, 2, t), "2 could not be converted.");
        assert_eq!(summary_line(0, 0, t), "Nothing was converted.");
    }

    #[test]
    fn rows_name_what_they_are() {
        let t = Lang::En.strings();
        let d = |reader, kind, program| Detected { reader, kind, program, needs_password: false };
        assert_eq!(kind_label(&d(Reader::WordPerfect, Kind::Text, Program::WordPerfect), t), "WordPerfect document");
        assert_eq!(kind_label(&d(Reader::Works, Kind::Spreadsheet, Program::Lotus), t), "Lotus 1-2-3 spreadsheet");
        assert_eq!(kind_label(&d(Reader::Works, Kind::Database, Program::Works), t), "Works database");
        assert_eq!(kind_label(&d(Reader::Works, Kind::Text, Program::Write), t), "Write document");
    }
}
