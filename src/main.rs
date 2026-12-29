use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use erechnung::input::{self, Input};
use erechnung::model;
use erechnung::text::Style;
use erechnung::check::{examine, parse};
use erechnung::{check, gui, html, repair, signature, text, view};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// E-Rechnungen ansehen und prüfen
///
/// Liest XRechnung, ZUGFeRD, Factur-X und Peppol BIS als XML (UBL, CII) oder als PDF mit eingebettetem XML.
#[derive(Parser)]
#[command(version, about, arg_required_else_help = true, disable_help_subcommand = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Startet die Oberfläche im Browser: ansehen, prüfen und reparieren per Drag-and-drop
    Gui {
        /// Fester Port; sonst wählt das System einen freien
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Nur die Adresse anzeigen, keinen Browser öffnen
        #[arg(long)]
        kein_browser: bool,
    },
    /// Zeigt eine Rechnung lesbar im Terminal
    #[command(alias = "show")]
    Zeigen {
        datei: PathBuf,
        /// Gibt die Rechnungsdaten als JSON aus
        #[arg(long)]
        json: bool,
    },
    /// Prüft Rechnungen gegen Schema und Regelwerke (Exit-Code 1, wenn eine ungültig ist)
    #[command(alias = "check", alias = "prüfen")]
    Pruefen {
        #[arg(required = true)]
        dateien: Vec<PathBuf>,
        /// Gibt die Ergebnisse als JSON aus
        #[arg(long)]
        json: bool,
        /// Nur das Ergebnis, keine einzelnen Meldungen
        #[arg(short, long)]
        kurz: bool,
        /// Listet zusätzlich jede einzelne Prüfung mit ihrem Status auf, auch die bestandenen
        #[arg(short, long)]
        alle: bool,
        /// Prüft zusätzlich eine Signatur, die in einer eigenen Datei liegt (.p7s oder XML)
        #[arg(long, value_name = "SIGNATURDATEI")]
        signatur: Option<PathBuf>,
    },
    /// Behebt formale Fehler in einer Kopie; Beträge und fehlende Angaben werden nie erfunden
    ///
    /// Das Original bleibt unverändert. Rechtlich berichtigen kann eine Rechnung nur, wer sie ausgestellt hat.
    #[command(alias = "repair")]
    Reparieren {
        datei: PathBuf,
        /// Zieldatei; Vorgabe: Name der Rechnung mit dem Zusatz „-repariert“
        #[arg(short = 'o', long)]
        ausgabe: Option<PathBuf>,
        /// Ergänzt eine fehlende Angabe: BT-10 (Leitweg-ID/Käuferreferenz), BT-34 (elektronische Adresse des
        /// Verkäufers) oder BT-49 (des Käufers), z. B. BT-49=rechnung@example.com oder BT-49=0204:991-12345-67
        #[arg(long, value_name = "FELD=WERT")]
        setze: Vec<String>,
        /// Zeigt nur, was geändert würde
        #[arg(long)]
        probe: bool,
    },
    /// Schreibt eine HTML-Ansicht mit Prüfergebnis und Anhängen
    Html {
        datei: PathBuf,
        /// Zieldatei; Vorgabe: Name der Rechnung mit Endung .html
        #[arg(short = 'o', long)]
        ausgabe: Option<PathBuf>,
        /// Öffnet die Ansicht im Browser
        #[arg(long)]
        oeffnen: bool,
    },
    /// Gibt das XML aus, auch wenn es in einem PDF steckt
    Xml {
        datei: PathBuf,
        #[arg(short = 'o', long)]
        ausgabe: Option<PathBuf>,
    },
    /// Speichert die Anhänge der Rechnung
    #[command(alias = "anhänge", alias = "attachments")]
    Anhaenge {
        datei: PathBuf,
        /// Zielordner
        #[arg(short = 'o', long, default_value = ".")]
        ordner: PathBuf,
    },
    /// Nennt die Versionen der eingebauten Regelwerke
    Regeln,
}

fn main() -> ExitCode {
    // Eigener Stapel: tief verschachteltes XML und rekursive Regeln brauchen Reserven.
    let run = std::thread::Builder::new().stack_size(256 << 20).spawn(run).expect("Thread");
    match run.join() {
        Ok(Ok(code)) => code,
        Ok(Err(e)) => {
            // `erechnung zeigen … | head` ist kein Fehler.
            if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe) {
                return ExitCode::SUCCESS;
            }
            eprintln!("Fehler: {}", text::clean(&format!("{e:#}")));
            ExitCode::from(2)
        }
        Err(_) => ExitCode::from(2),
    }
}

fn style() -> Style {
    let tty = std::io::stdout().is_terminal();
    let width = std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(100usize);
    Style { color: tty && std::env::var_os("NO_COLOR").is_none(), width: width.clamp(60, 120), cut: tty }
}

fn embedded(i: &Input) -> &[(String, Vec<u8>)] {
    i.pdf.as_ref().map_or(&[], |p| &p.files)
}

fn run() -> Result<ExitCode> {
    let mut out = std::io::stdout().lock();
    match Cli::parse().command {
        Command::Gui { port, kein_browser } => {
            let gui = gui::Gui::bind(port)?;
            writeln!(out, "Oberfläche: {}\nBeenden mit Strg+C oder im Browser über „Programm beenden“.", gui.url())?;
            out.flush()?;
            if !kein_browser && open(gui.url().as_ref()).is_err() {
                writeln!(out, "Kein Browser gefunden; bitte die Adresse selbst öffnen.")?;
            }
            drop(out);
            gui.run()?;
        }
        Command::Zeigen { datei, json } => {
            let i = input::load(&datei)?;
            if json {
                let doc = parse(&i)?;
                let inv = model::read(doc.root_element(), input::detect(doc.root_element())?);
                writeln!(out, "{}", serde_json::to_string_pretty(&inv)?)?;
                return Ok(ExitCode::SUCCESS);
            }
            let c = examine(&i, None)?;
            let st = style();
            write!(out, "{}", text::invoice(&view::build(&c.invoice), &c.invoice, embedded(&i), &st))?;
            writeln!(out)?;
            write!(out, "{}", text::report(&c.report, &st, true))?;
            if !c.report.findings.is_empty() {
                writeln!(out, "Einzelheiten: erechnung pruefen {}", datei.display())?;
            }
        }
        Command::Pruefen { dateien, json, kurz, alle, signatur } => {
            if signatur.is_some() && dateien.len() > 1 {
                bail!("--signatur gilt für genau eine Rechnung");
            }
            let st = style();
            let (mut invalid, mut failed) = (false, false);
            let mut results = vec![];
            for (n, f) in dateien.iter().enumerate() {
                let mut r = input::load(f).and_then(|i| {
                    let detached = signatur.as_ref().map(|p| {
                        let sig = std::fs::read(p).with_context(|| format!("{} nicht lesbar", p.display()))?;
                        signature::detached(&sig, &i.raw).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))
                    });
                    examine(&i, detached.transpose()?)
                });
                if let (Ok(c), false) = (&mut r, alle) {
                    c.report.checks.clear();
                }
                match &r {
                    Ok(c) => invalid |= !c.report.valid,
                    Err(_) => failed = true,
                }
                if json {
                    results.push(match r {
                        Ok(c) => serde_json::json!({ "file": f, "report": c.report }),
                        Err(e) => serde_json::json!({ "file": f, "error": format!("{e:#}") }),
                    });
                    continue;
                }
                if dateien.len() > 1 {
                    if n > 0 {
                        writeln!(out)?;
                    }
                    writeln!(out, "{}", text::clean(&f.display().to_string()))?;
                }
                match r {
                    Ok(c) => {
                        write!(out, "{}", text::report(&c.report, &st, kurz))?;
                        if alle {
                            write!(out, "{}", text::checks(&c.report, &st))?;
                        }
                    }
                    Err(e) if dateien.len() == 1 => return Err(e),
                    Err(e) => writeln!(out, "Nicht prüfbar: {}", text::clean(&format!("{e:#}")))?,
                }
            }
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&results)?)?;
            }
            return Ok(ExitCode::from(if failed { 2 } else { invalid as u8 }));
        }
        Command::Reparieren { datei, ausgabe, setze, probe } => {
            let set = setze
                .iter()
                .map(|s| s.split_once('=').map(|(k, v)| (k.trim().to_uppercase(), v.trim().to_string())))
                .collect::<Option<Vec<_>>>()
                .context("--setze erwartet FELD=WERT, zum Beispiel BT-10=04011000-12345-34")?;
            let bytes = std::fs::read(&datei).with_context(|| format!("{} nicht lesbar", datei.display()))?;
            let r = repair::repair(&bytes, &set)?;
            let st = style();
            writeln!(out, "Vorher:  {}", r.before.as_ref().map_or("nicht lesbar".into(), text::verdict))?;
            if r.changes.is_empty() {
                writeln!(out, "Nichts gefunden, was sich ohne Kenntnis des Sachverhalts beheben lässt.")?;
            } else {
                writeln!(out, "Nachher: {}\n\nÄnderungen:", text::verdict(&r.after))?;
                for c in &r.changes {
                    writeln!(out, "  - {}", text::clean(c).replace('\n', " "))?;
                }
            }
            if !r.after.findings.is_empty() {
                writeln!(out, "\nVerbleibende Meldungen")?;
                write!(out, "{}", text::report(&r.after, &st, false))?;
            }
            if !r.changes.is_empty() && !probe {
                let target = ausgabe.unwrap_or_else(|| {
                    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
                    datei.with_file_name(format!("{}-repariert.{}", part(datei.file_stem()), part(datei.extension())))
                });
                // Nie überschreiben, schon gar nicht das Original
                let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        anyhow::anyhow!("{} existiert schon; Zieldatei bitte mit -o angeben", target.display())
                    } else {
                        anyhow::Error::new(e).context(format!("{} nicht beschreibbar", target.display()))
                    }
                })?;
                f.write_all(&r.file)?;
                writeln!(out, "\n{} geschrieben. Maßgeblich bleibt das Original.", target.display())?;
            }
            return Ok(ExitCode::from(!r.after.valid as u8));
        }
        Command::Html { datei, ausgabe, oeffnen } => {
            let i = input::load(&datei)?;
            let c = examine(&i, None)?;
            // Ohne ausdrücklichen Namen nur eigene frühere Ausgaben überschreiben
            let target = match ausgabe {
                Some(p) => p,
                None => {
                    let p = datei.with_extension("html");
                    if p.exists() && !std::fs::read(&p).is_ok_and(|b| b.starts_with(html::MARKER.as_bytes())) {
                        bail!("{} existiert schon; Zieldatei bitte mit -o angeben", p.display());
                    }
                    p
                }
            };
            let page = html::page(&view::build(&c.invoice), &c.invoice, embedded(&i), Some(&c.report));
            std::fs::write(&target, page).with_context(|| format!("{} nicht beschreibbar", target.display()))?;
            writeln!(out, "{} geschrieben. {}", target.display(), text::verdict(&c.report))?;
            if oeffnen {
                open(target.canonicalize()?.as_os_str())?;
            }
        }
        Command::Xml { datei, ausgabe } => {
            let i = input::load(&datei)?;
            match ausgabe {
                Some(p) => {
                    std::fs::write(&p, utf8_declaration(&i.xml)).with_context(|| format!("{} nicht beschreibbar", p.display()))?;
                    writeln!(out, "{} geschrieben.", p.display())?;
                }
                None => out.write_all(utf8_declaration(&i.xml).as_bytes())?,
            }
        }
        Command::Anhaenge { datei, ordner } => {
            let i = input::load(&datei)?;
            let doc = parse(&i)?;
            let inv = model::read(doc.root_element(), input::detect(doc.root_element())?);
            std::fs::create_dir_all(&ordner)?;
            let own = inv.attachments.iter().filter_map(|a| {
                let name = a.filename.as_deref().or(a.id.as_deref()).unwrap_or("anhang");
                Some((name, a.data.as_deref()?))
            });
            let mut n = 0;
            for (name, data) in own.chain(embedded(&i).iter().map(|(n, d)| (n.as_str(), d.as_slice()))) {
                let p = save(&ordner, name, data)?;
                writeln!(out, "{} ({})", p.display(), view::size(data.len()))?;
                n += 1;
            }
            for u in inv.attachments.iter().filter(|a| a.data.is_none()).filter_map(|a| a.url.as_ref()) {
                writeln!(out, "Nur verlinkt, nicht geladen: {}", text::clean(u))?;
            }
            if n == 0 {
                writeln!(out, "Keine eingebetteten Anhänge.")?;
            }
        }
        Command::Regeln => write!(out, "{}", check::versions())?,
    }
    Ok(ExitCode::SUCCESS)
}

/// Der Text liegt als UTF-8 vor; eine andere Angabe in der XML-Deklaration wäre falsch.
fn utf8_declaration(xml: &str) -> String {
    if let Some((decl, rest)) = xml.split_once("?>")
        && decl.trim_start().starts_with("<?xml ")
    {
        return format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{rest}");
    }
    xml.to_string()
}

/// Speichert unter dem Namen aus der Rechnung, ohne Pfadanteile und ohne Bestehendes zu überschreiben.
fn save(dir: &Path, name: &str, data: &[u8]) -> Result<PathBuf> {
    let base: String = text::clean(name)
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| if "<>:\"|?*\n".contains(c) { '_' } else { c })
        .collect();
    let base = base.trim().trim_start_matches('.');
    let base = if base.is_empty() { "anhang" } else { base };
    let (stem, ext) = base.rsplit_once('.').map_or((base, String::new()), |(s, e)| (s, format!(".{e}")));
    for n in 1..1000 {
        let file = if n == 1 { base.to_string() } else { format!("{stem}-{n}{ext}") };
        let p = dir.join(file);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(mut f) => {
                f.write_all(data)?;
                return Ok(p);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("{} nicht beschreibbar", p.display())),
        }
    }
    bail!("zu viele Dateien namens {base}")
}

/// Öffnet eine Datei oder Adresse im Browser.
fn open(p: &std::ffi::OsStr) -> Result<()> {
    let mut c = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        std::process::Command::new("explorer")
    } else {
        std::process::Command::new("xdg-open")
    };
    // Ausgaben des Browsers gehören nicht ins Terminal.
    c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c.arg(p).spawn().context("Browser nicht gefunden")?;
    Ok(())
}
