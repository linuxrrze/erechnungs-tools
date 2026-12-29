//! Oberfläche im Browser: ein kleiner Server, der nur auf diesem Rechner erreichbar ist.
//!
//! Schutz vor fremden Webseiten: zufälliger Schlüssel im Pfad, Prüfung von Host und Origin (DNS-Rebinding, CSRF)
//! und JSON als Pflichtformat. Der Server speichert nichts; jede Anfrage bringt ihre Datei mit.

use crate::check::{self, Checked};
use crate::input::{self, Input};
use crate::{html, repair, signature, text, view};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use tiny_http::{Header, Method, Request, Response, Server};

/// Obergrenze je Anfrage; die Datei ist darin um ein Drittel größer kodiert.
const MAX_BODY: u64 = 400 << 20;
const THREADS: usize = 4;

#[derive(Deserialize)]
struct Job {
    data: String,
    signature: Option<String>,
    #[serde(default)]
    set: Vec<(String, String)>,
}

pub struct Gui {
    server: Server,
    port: u16,
    token: String,
    stop: AtomicBool,
}

impl Gui {
    pub fn bind(port: u16) -> Result<Gui> {
        let server = Server::http(("127.0.0.1", port)).map_err(|e| anyhow!("Port {port} nicht verfügbar: {e}"))?;
        let port = server.server_addr().to_ip().context("keine Netzwerkadresse")?.port();
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|e| anyhow!("kein Zufall verfügbar: {e}"))?;
        let token = random.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Gui { server, port, token, stop: AtomicBool::new(false) })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/{}/", self.port, self.token)
    }

    /// Läuft, bis die Oberfläche beendet wird.
    pub fn run(&self) -> Result<()> {
        std::thread::scope(|s| {
            for _ in 0..THREADS {
                // Großer Stapel wie im Hauptprogramm: tief verschachteltes XML
                std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, || self.work())?;
            }
            Ok(())
        })
    }

    fn work(&self) {
        while !self.stop.load(Ordering::SeqCst) {
            if let Ok(r) = self.server.recv() {
                self.handle(r);
            }
        }
    }

    fn handle(&self, mut r: Request) {
        let (status, mime, body) = self.answer(&mut r);
        let mut response = Response::from_data(body).with_status_code(status);
        for (k, v) in [
            ("Content-Type", mime),
            ("Cache-Control", "no-store"),
            ("Referrer-Policy", "no-referrer"),
            ("X-Content-Type-Options", "nosniff"),
            ("X-Frame-Options", "DENY"),
            // Der Rahmen mit der Rechnung erbt diese Regeln und braucht deshalb eingebettete Formatierung.
            (
                "Content-Security-Policy",
                "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; \
                 img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            ),
        ] {
            response.add_header(Header::from_bytes(k, v).expect("feste Kopfzeile"));
        }
        let _ = r.respond(response);
        if self.stop.load(Ordering::SeqCst) {
            (0..THREADS).for_each(|_| self.server.unblock());
        }
    }

    fn answer(&self, r: &mut Request) -> (u16, &'static str, Vec<u8>) {
        const TEXT: &str = "text/plain; charset=utf-8";
        let header = |name: &str| {
            r.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
        };
        let hosts = [format!("127.0.0.1:{}", self.port), format!("localhost:{}", self.port)];
        let host = header("Host").unwrap_or_default();
        if !hosts.contains(&host) || header("Origin").is_some_and(|o| o != format!("http://{host}")) {
            return (403, TEXT, "Zugriff nicht erlaubt".into());
        }
        let Some(path) = r.url().strip_prefix(&format!("/{}/", self.token)).map(str::to_string) else {
            return (404, TEXT, "Nicht gefunden. Bitte die im Terminal angezeigte Adresse verwenden.".into());
        };
        match (r.method(), path.as_str()) {
            (Method::Get, "") => (200, "text/html; charset=utf-8", include_bytes!("gui/index.html").to_vec()),
            (Method::Get, "app.js") => (200, "text/javascript; charset=utf-8", include_bytes!("gui/app.js").to_vec()),
            (Method::Get, "app.css") => (200, "text/css; charset=utf-8", include_bytes!("gui/app.css").to_vec()),
            (Method::Post, action @ ("pruefen" | "html" | "reparieren" | "ende")) => {
                if !header("Content-Type").is_some_and(|t| t.starts_with("application/json")) {
                    return (415, TEXT, "JSON erwartet".into());
                }
                if action == "ende" {
                    self.stop.store(true, Ordering::SeqCst);
                    return (200, "application/json", b"{}".to_vec());
                }
                let mut body = vec![];
                let read = r.as_reader().take(MAX_BODY + 1).read_to_end(&mut body);
                let result = if read.is_err() {
                    Err(anyhow!("Übertragung abgebrochen"))
                } else if body.len() as u64 > MAX_BODY {
                    Err(anyhow!("Die Datei ist zu groß"))
                } else {
                    // Ein Programmfehler bei einer Datei soll die Oberfläche nicht beenden.
                    std::panic::catch_unwind(|| run(action, &body))
                        .unwrap_or_else(|_| Err(anyhow!("Interner Fehler bei dieser Datei")))
                };
                let v = result.unwrap_or_else(|e| json!({ "error": text::clean(&format!("{e:#}")) }));
                (200, "application/json", v.to_string().into_bytes())
            }
            _ => (404, TEXT, "Nicht gefunden".into()),
        }
    }
}

fn run(action: &str, body: &[u8]) -> Result<Value> {
    let job: Job = serde_json::from_slice(body).context("Anfrage nicht lesbar")?;
    let bytes = STANDARD.decode(&job.data).context("Anfrage nicht lesbar")?;
    if action == "reparieren" {
        if job.signature.is_some() {
            bail!("Zur Rechnung gehört eine Signaturdatei; jede Änderung würde die Signatur zerstören");
        }
        let set: Vec<_> = job.set.into_iter().filter(|x| !x.1.trim().is_empty()).collect();
        let r = repair::repair(&bytes, &set)?;
        return Ok(json!({
            "changes": r.changes,
            "verdict": text::verdict(&r.after),
            "valid": r.after.valid,
            "findings": r.after.findings,
            "data": STANDARD.encode(&r.file),
        }));
    }
    let i = input::parse(&bytes)?;
    let detached = match &job.signature {
        Some(s) => {
            let s = STANDARD.decode(s).context("Anfrage nicht lesbar")?;
            Some(signature::detached(&s, &i.raw).map_err(|e| anyhow!("Signaturdatei: {e}"))?)
        }
        None => None,
    };
    let c = check::examine(&i, detached)?;
    match action {
        "html" => Ok(json!({ "html": page(&i, &c, true) })),
        "pruefen" => Ok(result(&i, &c)),
        _ => bail!("unbekannt"),
    }
}

fn page(i: &Input, c: &Checked, report: bool) -> String {
    let files = i.pdf.as_ref().map_or(&[][..], |p| &p.files);
    html::page(&view::build(&c.invoice), &c.invoice, files, report.then_some(&c.report))
}

fn result(i: &Input, c: &Checked) -> Value {
    let (inv, r) = (&c.invoice, &c.report);
    let v = view::build(inv);
    // Diese Angaben kann der Anwender bei der Reparatur ergänzen.
    let missing: Vec<&str> = [
        ("BT-10", &inv.buyer_reference),
        ("BT-34", &inv.seller.endpoint),
        ("BT-49", &inv.buyer.endpoint),
    ]
    .into_iter()
    .filter(|x| x.1.is_none())
    .map(|x| x.0)
    .collect();
    json!({
        "title": v.title,
        "seller": inv.seller.name,
        "total": v.totals.last().map(|t| &t.1),
        "verdict": text::verdict(r),
        "valid": r.valid,
        "profile": r.profile,
        "syntax": r.syntax,
        "findings": r.findings,
        "checks": r.checks,
        "missing": missing,
        "signed": r.checks.iter().any(|c| c.id == "Unversehrtheit"),
        "html": page(i, c, false),
    })
}
