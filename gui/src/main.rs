// Unter Windows kein Konsolenfenster neben dem eigenen
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("erechnung-gui {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Aufruf: erechnung-gui [DATEI …]\n\nÖffnet ein Fenster zum Ansehen, Prüfen und Reparieren von E-Rechnungen (XML oder PDF).");
        return ExitCode::SUCCESS;
    }
    match erechnung_gui::run(args.into_iter().map(PathBuf::from).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Fenster nicht möglich: {e}");
            ExitCode::from(2)
        }
    }
}
