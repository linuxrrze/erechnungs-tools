//! Dateinamen aus Rechnungen und das Öffnen im Browser

use crate::text;
use anyhow::{Context, Result};
use std::ffi::OsStr;
use std::process::{Command, Stdio};

/// Dateiname aus der Rechnung ohne Pfadanteile und ohne Zeichen, die ein Dateisystem ablehnt
pub fn safe_name(name: &str) -> String {
    let base: String = text::clean(name)
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| if "<>:\"|?*\n".contains(c) { '_' } else { c })
        .collect();
    let base = base.trim().trim_start_matches('.');
    if base.is_empty() { "anhang".into() } else { base.into() }
}

/// Öffnet eine Datei oder Adresse im Browser.
pub fn open(p: &OsStr) -> Result<()> {
    let mut c = Command::new(if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    });
    // Ausgaben des Browsers gehören nicht ins Terminal.
    c.stdout(Stdio::null()).stderr(Stdio::null());
    c.arg(p).spawn().context("Browser nicht gefunden")?;
    Ok(())
}
