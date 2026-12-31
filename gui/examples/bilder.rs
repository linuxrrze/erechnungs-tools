//! Bedient das echte Fenster mit den Beispielrechnungen, prüft, was es zeigt, und speichert Bilder.
//!
//!     xvfb-run -a cargo run -p erechnung-gui --example bilder -- ZIELORDNER

use erechnung_gui::{App, AppWindow, build, open_files};
use slint::{ComponentHandle, Model};
use std::path::{Path, PathBuf};
use std::time::Duration;

type Step = Box<dyn Fn(&AppWindow) -> bool>;

fn picture(w: &AppWindow, file: &Path) {
    let p = w.window().take_snapshot().expect("Bild");
    image::save_buffer(file, p.as_bytes(), p.width(), p.height(), image::ExtendedColorType::Rgba8).expect("Bild gespeichert");
}

fn app(w: &AppWindow) -> App<'_> {
    w.global()
}

fn main() {
    let out = PathBuf::from(std::env::args_os().nth(1).expect("Zielordner"));
    std::fs::create_dir_all(&out).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let f = |n: &str| root.join(n);
    let first = vec![f("docs/beispiele/rechnung-fehlerhaft.xml"), f("docs/beispiele/rechnung.xml"), f("tests/data/signatur/BAD-pdf-geaendert.pdf")];
    let broken = f("Cargo.toml");
    let all: Vec<PathBuf> = ["tests/data/signatur", "tests/data/pdf", "tests/data/valid"]
        .iter()
        .flat_map(|d| std::fs::read_dir(f(d)).expect("Testdaten"))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "xml" || e == "pdf"))
        .collect();
    assert!(all.len() > 10);

    let w = build(vec![]).expect("Fenster");
    w.window().set_size(slint::LogicalSize::new(1180., 800.));

    // Name des Bildes, Aktion, Bedingung, auf die gewartet wird
    let steps: Vec<(&str, Step, Step)> = vec![
        ("start", Box::new(|_| true), Box::new(move |w| app(w).get_current() == -1)),
        (
            "rechnung",
            Box::new(move |_| { open_files(first.clone()); true }),
            Box::new(move |w| {
                let a = app(w);
                a.get_docs().iter().all(|d| d.level != 2)
                    && a.get_ready()
                    && a.get_verdict() == "Ungültig: 3 Fehler, 1 Warnung"
                    && a.get_docs().row_data(1).unwrap().verdict == "Gültig"
                    && a.get_docs().row_data(2).unwrap().level == 4
                    && a.get_positions().row_count() > 0
            }),
        ),
        ("meldungen", Box::new(move |w| { app(w).invoke_show_tab(1); true }), Box::new(move |w| app(w).get_findings().row_count() == 4)),
        ("pruefungen", Box::new(move |w| { app(w).invoke_show_tab(2); true }), Box::new(move |w| app(w).get_checks().row_count() > 20)),
        (
            "suche",
            Box::new(move |w| { app(w).set_search("BR-DE-15".into()); app(w).invoke_refilter(); true }),
            Box::new(move |w| app(w).get_checks().iter().any(|c| c.id == "BR-DE-15" && c.level == 4) && app(w).get_checks().row_count() < 6),
        ),
        (
            "reparatur",
            Box::new(move |w| { app(w).invoke_show_tab(3); true }),
            Box::new(move |w| !app(w).get_repairing() && app(w).get_changes().row_count() > 0 && app(w).get_missing().row_count() == 1),
        ),
        (
            "ergaenzt",
            Box::new(move |w| { app(w).invoke_set_field("BT-10".into(), "04011000-12345-34".into()); app(w).invoke_apply_fields(); true }),
            Box::new(move |w| !app(w).get_repairing() && app(w).get_after_level() == 0),
        ),
        (
            "kopie",
            Box::new(move |w| { app(w).invoke_view_repaired(); true }),
            Box::new(move |w| app(w).get_ready() && app(w).get_verdict().starts_with("Gültig") && app(w).get_docs().row_count() == 4),
        ),
        (
            "unlesbar",
            Box::new(move |_| { open_files(vec![broken.clone()]); true }),
            Box::new(move |w| !app(w).get_error().is_empty() && !app(w).get_ready()),
        ),
        (
            "viele",
            Box::new(move |_| { open_files(all.clone()); true }),
            Box::new(move |w| app(w).get_docs().iter().all(|d| d.level != 2)),
        ),
        // Jede Rechnung in jeder Ansicht zeigen
        (
            "alle",
            Box::new(move |w| {
                for d in app(w).get_docs().iter() {
                    app(w).invoke_select(d.id);
                    for tab in 0..4 {
                        app(w).invoke_show_tab(tab);
                        w.window().take_snapshot().expect("Bild");
                    }
                }
                true
            }),
            Box::new(move |w| !app(w).get_repairing()),
        ),
        (
            "geschlossen",
            Box::new(move |w| { while app(w).get_current() >= 0 { app(w).invoke_close(app(w).get_current()); } true }),
            Box::new(move |w| app(w).get_docs().row_count() == 0),
        ),
    ];

    let weak = w.as_weak();
    let failed = std::rc::Rc::new(std::cell::Cell::new(true));
    let (result, mut at, mut started, mut waited) = (failed.clone(), 0, false, 0);
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(200), move || {
        let Some(w) = weak.upgrade() else { return };
        let Some((name, action, done)) = steps.get(at) else {
            result.set(false);
            let _ = slint::quit_event_loop();
            return;
        };
        if !started {
            action(&w);
            (started, waited) = (true, 0);
        } else if done(&w) {
            picture(&w, &out.join(format!("{name}.png")));
            println!("ok {name}");
            (at, started) = (at + 1, false);
        } else {
            waited += 1;
            if waited > 150 {
                println!("FEHLER {name}: {} / {}", w.global::<App>().get_verdict(), w.global::<App>().get_error());
                picture(&w, &out.join(format!("{name}-FEHLER.png")));
                let _ = slint::quit_event_loop();
            }
        }
    });
    w.run().expect("Fenster");
    if failed.get() {
        std::process::exit(1);
    }
}
