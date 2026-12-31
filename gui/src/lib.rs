//! Fenster zum Ansehen, Prüfen und Reparieren. Gelesen und geprüft wird in eigenen Threads,
//! der Zustand liegt im Thread der Oberfläche.

mod rows;

use anyhow::{Context, Result, anyhow, bail};
use erechnung::check::{self, Checked, Report};
use erechnung::view::{self, View};
use erechnung::{files, html, input, repair, signature, text};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

slint::include_modules!();

/// So viele Rechnungen werden gleichzeitig geprüft; der Rechner soll bedienbar bleiben.
const PARALLEL: usize = 3;
const MAX_SIZE: u64 = 200 * 1024 * 1024;

type Bytes = Arc<Vec<u8>>;

#[derive(Clone)]
enum Source {
    Path(PathBuf),
    Loaded(Bytes),
}

struct Examined {
    bytes: Bytes,
    checked: Checked,
    view: View,
    /// Im PDF eingebettete weitere Dateien
    files: Vec<(String, Vec<u8>)>,
}

struct Repair {
    file: Bytes,
    changes: Vec<String>,
    after: Report,
}

struct Doc {
    id: i32,
    name: String,
    /// Fehlt bei der reparierten Kopie, die nur im Speicher liegt.
    path: Option<PathBuf>,
    source: Source,
    signature: Option<(String, Source)>,
    /// Zählt die Aufträge; ein überholtes Ergebnis wird verworfen.
    round: u32,
    waiting: bool,
    result: Option<Result<Examined, String>>,
    repair: Option<Result<Repair, String>>,
    repairing: bool,
    values: BTreeMap<String, String>,
}

#[derive(Default)]
struct State {
    window: Weak<AppWindow>,
    docs: Vec<Doc>,
    current: i32,
    next: i32,
    running: usize,
    /// Zuletzt gespeicherte HTML-Seite
    page: Option<PathBuf>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Zugriff auf den Zustand. Angezeigt wird erst danach, denn die Oberfläche ruft wieder hierher zurück.
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

fn window() -> Option<AppWindow> {
    STATE.with_borrow(|s| s.window.upgrade())
}

impl State {
    fn doc(&mut self, id: i32) -> Option<&mut Doc> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    fn shown(&self) -> Option<&Doc> {
        self.docs.iter().find(|d| d.id == self.current)
    }

    fn examined(&self) -> Option<(&Doc, &Examined)> {
        let d = self.shown()?;
        Some((d, d.result.as_ref()?.as_ref().ok()?))
    }

    fn add(&mut self, name: String, source: Source) -> i32 {
        self.next += 1;
        self.docs.push(Doc {
            id: self.next,
            name,
            path: if let Source::Path(p) = &source { Some(p.clone()) } else { None },
            source,
            signature: None,
            round: 0,
            waiting: true,
            result: None,
            repair: None,
            repairing: false,
            values: BTreeMap::new(),
        });
        self.next
    }
}

impl Doc {
    /// Neu prüfen, etwa nach einem Wechsel der Signaturdatei
    fn again(&mut self) {
        self.round += 1;
        self.waiting = true;
        self.result = None;
        self.repair = None;
        self.repairing = false;
    }
}

// ------------------------------------------------------------------ Arbeit im Hintergrund

fn read(s: &Source) -> Result<Bytes> {
    match s {
        Source::Loaded(b) => Ok(b.clone()),
        Source::Path(p) => {
            let info = std::fs::metadata(p).context("Datei nicht lesbar")?;
            if !info.is_file() {
                bail!("Das ist keine Datei");
            }
            if info.len() > MAX_SIZE {
                bail!("Die Datei ist mit {} zu groß für eine Rechnung", view::size(info.len() as usize));
            }
            Ok(Arc::new(std::fs::read(p).context("Datei nicht lesbar")?))
        }
    }
}

fn examine(source: &Source, sig: Option<&Source>) -> Result<Examined> {
    let bytes = read(source)?;
    let i = input::parse(&bytes)?;
    let detached = match sig {
        Some(s) => Some(signature::detached(&*read(s).context("Signaturdatei")?, &i.raw).map_err(|e| anyhow!("Signaturdatei: {e}"))?),
        None => None,
    };
    let checked = check::examine(&i, detached)?;
    let view = view::build(&checked.invoice);
    Ok(Examined { bytes, view, checked, files: i.pdf.map(|p| p.files).unwrap_or_default() })
}

/// Führt `job` in einem Thread aus und `done` danach im Thread der Oberfläche. Auch ein Absturz
/// an einer kaputten Datei wird so zu einer Meldung.
fn background<T: Send + 'static>(job: impl FnOnce() -> Result<T> + Send + 'static, done: impl FnOnce(Result<T, String>) + Send + 'static) {
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
            .unwrap_or_else(|_| Err(anyhow!("Interner Fehler beim Verarbeiten dieser Datei")))
            .map_err(|e| text::clean(&format!("{e:#}")));
        // Ohne Oberfläche braucht das Ergebnis niemand mehr.
        let _ = slint::invoke_from_event_loop(move || done(r));
    });
}

fn work() {
    loop {
        let job = with(|s| {
            if s.running >= PARALLEL {
                return None;
            }
            let d = s.docs.iter_mut().find(|d| d.waiting)?;
            d.waiting = false;
            let job = (d.id, d.round, d.source.clone(), d.signature.as_ref().map(|x| x.1.clone()));
            s.running += 1;
            Some(job)
        });
        let Some((id, round, source, sig)) = job else { return };
        background(
            move || examine(&source, sig.as_ref()),
            move |r| {
                let current = with(|s| {
                    s.running -= 1;
                    let current = s.current == id;
                    if let Some(d) = s.doc(id).filter(|d| d.round == round) {
                        // Ab jetzt gilt der gelesene Stand, auch wenn sich die Datei ändert.
                        if let Ok(e) = &r {
                            d.source = Source::Loaded(e.bytes.clone());
                        }
                        d.result = Some(r);
                    }
                    current
                });
                show_list();
                if current {
                    show_doc();
                }
                work();
            },
        );
    }
}

fn start_repair() {
    let job = with(|s| {
        let id = s.current;
        let d = s.doc(id)?;
        if d.repairing || !matches!(d.result, Some(Ok(_))) {
            return None;
        }
        d.repairing = true;
        let set: Vec<_> = d.values.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), v.trim().to_string())).collect();
        Some((id, d.round, d.source.clone(), d.signature.is_some(), set))
    });
    let Some((id, round, source, signed, set)) = job else { return };
    show_repair();
    background(
        move || {
            if signed {
                bail!("Zur Rechnung gehört eine Signaturdatei; jede Änderung würde die Signatur zerstören");
            }
            let r = repair::repair(&*read(&source)?, &set)?;
            Ok(Repair { file: Arc::new(r.file), changes: r.changes, after: r.after })
        },
        move |r| {
            with(|s| {
                if let Some(d) = s.doc(id).filter(|d| d.round == round) {
                    d.repairing = false;
                    d.repair = Some(r);
                }
            });
            show_repair();
        },
    );
}

// ------------------------------------------------------------------ Dateien

/// Öffnet Dateien; eine Signaturdatei kommt zur gerade gezeigten Rechnung.
pub fn open_files(paths: Vec<PathBuf>) {
    with(|s| {
        let mut first = true;
        for p in paths {
            let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned();
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase());
            let id = s.current;
            if matches!(ext.as_deref(), Some("p7s" | "sig"))
                && let Some(d) = s.doc(id)
            {
                d.signature = Some((name, Source::Path(p)));
                d.again();
                continue;
            }
            let id = s.add(name, Source::Path(p));
            // Beim Öffnen mehrerer Dateien bleibt die erste sichtbar.
            if first {
                s.current = id;
                first = false;
            }
        }
    });
    show();
    work();
}

fn dialog(f: impl FnOnce(rfd::FileDialog) -> Option<Vec<PathBuf>> + Send + 'static, done: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
    std::thread::spawn(move || {
        if let Some(p) = f(rfd::FileDialog::new()) {
            let _ = slint::invoke_from_event_loop(move || done(p));
        }
    });
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn write(p: &Path, originals: &[PathBuf], data: &[u8]) -> Result<()> {
    if originals.iter().any(|o| same_file(o, p)) {
        bail!("{} ist eine geöffnete Rechnung und bleibt unverändert; bitte einen anderen Namen wählen", p.display());
    }
    std::fs::write(p, data).with_context(|| format!("{} nicht beschreibbar", p.display()))
}

/// Fragt nach dem Ziel und schreibt. Das Original wird auch auf Wunsch nicht überschrieben.
fn save(name: String, data: impl FnOnce() -> Vec<u8> + Send + 'static, is_page: bool) {
    let (folder, originals) = with(|s| {
        let folder = s.shown().and_then(|d| d.path.as_ref()?.parent().map(Path::to_path_buf));
        (folder, s.docs.iter().filter_map(|d| d.path.clone()).collect::<Vec<_>>())
    });
    dialog(
        move |mut d| {
            if let Some(f) = folder.filter(|f| f.is_dir()) {
                d = d.set_directory(f);
            }
            d.set_file_name(files::safe_name(&name)).save_file().map(|p| vec![p])
        },
        move |p| {
            let Some(p) = p.into_iter().next() else { return };
            background(
                move || {
                    write(&p, &originals, &data())?;
                    Ok(p)
                },
                move |r| match r {
                    Ok(p) => {
                        message(&format!("Gespeichert: {}", p.display()), 0, is_page);
                        if is_page {
                            with(|s| s.page = Some(p));
                        }
                    }
                    Err(e) => message(&e, 4, false),
                },
            );
        },
    );
}

// ------------------------------------------------------------------ Anzeige

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn message(t: &str, level: i32, page: bool) {
    let Some(w) = window() else { return };
    let app = w.global::<App>();
    app.set_message(rows::clean(t));
    app.set_message_level(level);
    app.set_message_page(page);
}

/// Text und Stufe des Ergebnisses
fn outcome(d: &Doc) -> (SharedString, i32) {
    match &d.result {
        None => ("Wird geprüft …".into(), 2),
        Some(Err(_)) => ("Nicht prüfbar".into(), 4),
        Some(Ok(e)) => rows::verdict(&e.checked.report),
    }
}

fn show() {
    show_list();
    show_doc();
}

fn show_list() {
    let Some(w) = window() else { return };
    let docs = with(|s| {
        s.docs
            .iter()
            .map(|d| {
                let (verdict, level) = outcome(d);
                let info = match &d.result {
                    Some(Ok(e)) => {
                        let total = e.view.totals.last().map(|t| t.1.clone());
                        e.checked.invoice.seller.name.clone().into_iter().chain(total).collect::<Vec<_>>().join(", ")
                    }
                    _ => String::new(),
                };
                DocRow { id: d.id, name: rows::line(&d.name), info: rows::line(&info), verdict, level }
            })
            .collect()
    });
    w.global::<App>().set_docs(model(docs));
}

fn show_doc() {
    let Some(w) = window() else { return };
    let app = w.global::<App>();
    let shown = with(|s| {
        let Some(d) = s.shown() else {
            app.set_current(-1);
            app.set_ready(false);
            return None;
        };
        app.set_current(d.id);
        let (verdict, level) = outcome(d);
        app.set_verdict(verdict);
        app.set_level(level);
        app.set_signature(d.signature.as_ref().map_or(SharedString::new(), |x| rows::line(&x.0)));
        app.set_error(if let Some(Err(e)) = &d.result { rows::clean(e) } else { SharedString::new() });
        let Some(Ok(e)) = &d.result else {
            app.set_title(rows::line(&d.name));
            app.set_kind(SharedString::new());
            app.set_ready(false);
            return None;
        };
        let (v, r) = (&e.view, &e.checked.report);
        app.set_title(rows::line(&v.title));
        app.set_kind(rows::line(&format!("{}, {}", r.profile, r.syntax)));
        app.set_facts(model(rows::pairs(&v.facts)));
        app.set_parties(model(rows::parties(v)));
        app.set_notes(model(v.notes.iter().map(|n| rows::clean(n)).collect()));
        let (positions, more) = rows::positions(v);
        app.set_positions(model(positions));
        app.set_more_positions(more);
        app.set_totals(model(rows::totals(v)));
        app.set_taxes(model(rows::taxes(v)));
        app.set_payment(model(rows::pairs(&v.payment)));
        app.set_files(model(rows::files(&e.checked.invoice, &e.files)));
        app.set_findings(model(rows::findings(r)));
        app.set_ready(true);
        Some(())
    });
    if shown.is_some() {
        show_checks();
        show_repair();
    }
}

fn show_checks() {
    let Some(w) = window() else { return };
    let app = w.global::<App>();
    let (filter, search) = (app.get_filter(), app.get_search());
    if let Some(v) = with(|s| s.examined().map(|(_, e)| rows::checks(&e.checked.report, filter, &search))) {
        app.set_checks(model(v));
    }
}

fn show_repair() {
    let Some(w) = window() else { return };
    let app = w.global::<App>();
    let missing_repair = with(|s| {
        let (d, e) = s.examined()?;
        app.set_repairing(d.repairing || d.repair.is_none());
        app.set_before(text::verdict(&e.checked.report).into());
        let (mut error, mut changes, mut remaining) = (SharedString::new(), vec![], vec![]);
        match &d.repair {
            Some(Ok(r)) => {
                changes = r.changes.iter().map(|c| rows::clean(c)).collect();
                remaining = rows::findings(&r.after);
                let (after, level) = rows::verdict(&r.after);
                app.set_after(after);
                app.set_after_level(level);
            }
            Some(Err(e)) => error = rows::clean(e),
            None => {}
        }
        app.set_repair_error(error);
        app.set_changes(model(changes));
        app.set_remaining(model(remaining));
        let signed = d.signature.is_some() || e.checked.report.checks.iter().any(|c| c.id == "Unversehrtheit");
        app.set_missing(model(if signed { vec![] } else { rows::missing(&e.checked.invoice, &d.values) }));
        Some(d.repair.is_none() && !d.repairing)
    });
    // Gesucht wird erst, wenn jemand die Reparatur sehen will.
    if missing_repair == Some(true) && app.get_tab() == 3 {
        start_repair();
    }
}

// ------------------------------------------------------------------ Bedienung

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |x| x.0)
}

fn repaired_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((s, e)) => format!("{s}-repariert.{e}"),
        None => format!("{name}-repariert"),
    }
}

fn repaired() -> Option<(String, Bytes)> {
    with(|s| {
        let d = s.shown()?;
        Some((repaired_name(&d.name), d.repair.as_ref()?.as_ref().ok()?.file.clone()))
    })
}

fn connect(w: &AppWindow) {
    let app = w.global::<App>();
    app.on_open(|| {
        dialog(
            |d| d.add_filter("E-Rechnungen", &["xml", "pdf", "p7s", "sig", "XML", "PDF"]).add_filter("Alle Dateien", &["*"]).pick_files(),
            open_files,
        )
    });
    app.on_select(|id| {
        with(|s| s.current = id);
        show();
    });
    app.on_close(|id| {
        with(|s| {
            let Some(i) = s.docs.iter().position(|d| d.id == id) else { return };
            s.docs.remove(i);
            if s.current == id {
                s.current = s.docs.get(i).or(s.docs.last()).map_or(-1, |d| d.id);
            }
        });
        show();
    });
    app.on_save_html(|| {
        let page = with(|s| {
            let (d, e) = s.examined()?;
            let page = html::page(&e.view, &e.checked.invoice, &e.files, Some(&e.checked.report));
            Some((format!("{}.html", stem(&d.name)), page))
        });
        if let Some((name, page)) = page {
            save(name, move || page.into_bytes(), true);
        }
    });
    app.on_open_page(|| {
        if let Some(p) = with(|s| s.page.clone())
            && let Err(e) = files::open(p.as_os_str())
        {
            message(&format!("{e:#}"), 4, false);
        }
    });
    app.on_save_file(|index| {
        let file = with(|s| {
            let (_, e) = s.examined()?;
            rows::file(&e.checked.invoice, &e.files, index as usize)
        });
        if let Some((name, data)) = file {
            save(name, move || data, false);
        }
    });
    app.on_pick_signature(|| {
        let id = with(|s| s.current);
        dialog(
            |d| d.add_filter("Signaturdateien", &["p7s", "sig", "xml"]).add_filter("Alle Dateien", &["*"]).pick_file().map(|p| vec![p]),
            move |p| set_signature(id, p.into_iter().next()),
        );
    });
    app.on_drop_signature(|| set_signature(with(|s| s.current), None));
    app.on_refilter(show_checks);
    app.on_show_tab(|i| {
        if let Some(w) = window() {
            w.global::<App>().set_tab(i);
        }
        show_repair();
    });
    app.on_set_field(|k, v| {
        with(|s| {
            let id = s.current;
            if let Some(d) = s.doc(id) {
                d.values.insert(k.into(), v.into());
            }
        })
    });
    app.on_apply_fields(start_repair);
    app.on_save_repaired(|| {
        if let Some((name, data)) = repaired() {
            save(name, move || data.to_vec(), false);
        }
    });
    app.on_view_repaired(|| {
        if let Some((name, data)) = repaired() {
            with(|s| s.current = s.add(name, Source::Loaded(data)));
            if let Some(w) = window() {
                w.global::<App>().set_tab(0);
            }
            show();
            work();
        }
    });
}

fn set_signature(id: i32, path: Option<PathBuf>) {
    with(|s| {
        if let Some(d) = s.doc(id) {
            d.signature = path.map(|p| (p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(), Source::Path(p)));
            d.again();
        }
    });
    show();
    work();
}

/// Dateien, die auf das Fenster gezogen werden. Jede kommt als eigenes Ereignis.
fn accept_drops(w: &AppWindow) {
    let weak = w.as_weak();
    let dropped: std::rc::Rc<RefCell<Vec<PathBuf>>> = Default::default();
    w.window().on_winit_window_event(move |_, event| {
        let hover = |on| {
            if let Some(w) = weak.upgrade() {
                w.global::<App>().set_dropping(on);
            }
        };
        match event {
            WindowEvent::HoveredFile(_) => hover(true),
            WindowEvent::HoveredFileCancelled => hover(false),
            WindowEvent::DroppedFile(p) => {
                hover(false);
                dropped.borrow_mut().push(p.clone());
                if dropped.borrow().len() == 1 {
                    let dropped = dropped.clone();
                    // Kurz sammeln, damit bei mehreren Dateien die erste sichtbar bleibt
                    slint::Timer::single_shot(std::time::Duration::from_millis(50), move || open_files(dropped.take()));
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Baut das Fenster und öffnet die Dateien.
pub fn build(paths: Vec<PathBuf>) -> Result<AppWindow, slint::PlatformError> {
    let w = AppWindow::new()?;
    // Darüber finden Linux-Oberflächen Name und Symbol in der .desktop-Datei.
    let _ = slint::set_xdg_app_id("erechnung-gui");
    // Unter Wayland liefert das Fenstersystem hier keine gezogenen Dateien.
    w.global::<App>().set_can_drop(cfg!(not(target_os = "linux")) || std::env::var_os("WAYLAND_DISPLAY").is_none());
    with(|s| *s = State { window: w.as_weak(), current: -1, ..State::default() });
    connect(&w);
    accept_drops(&w);
    open_files(paths);
    Ok(w)
}

pub fn run(paths: Vec<PathBuf>) -> Result<(), slint::PlatformError> {
    build(paths)?.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn originals_are_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("erechnung-gui-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("x")).unwrap();
        let original = dir.join("a.xml");
        std::fs::write(&original, "alt").unwrap();
        // Auch auf einem anderen Weg zur selben Datei
        assert!(write(&dir.join("x/../a.xml"), &[original.clone()], b"neu").is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"alt");
        write(&dir.join("b.xml"), &[original], b"neu").unwrap();
        assert_eq!(std::fs::read(dir.join("b.xml")).unwrap(), b"neu");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names() {
        assert_eq!(repaired_name("a.b.xml"), "a.b-repariert.xml");
        assert_eq!(repaired_name("rechnung"), "rechnung-repariert");
        assert_eq!(stem("a.b.pdf"), "a.b");
    }

    #[test]
    fn unreadable_sources() {
        assert!(read(&Source::Path(std::env::temp_dir())).is_err());
        assert!(examine(&Source::Loaded(Arc::new(b"%PDF-1.7 kaputt".to_vec())), None).is_err());
    }
}
