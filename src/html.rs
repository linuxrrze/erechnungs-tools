//! Eigenständige HTML-Ansicht ohne Skripte und externe Inhalte

use crate::check::{Report, Severity};
use crate::model::Invoice;
use crate::text::{severity, verdict};
use crate::view::{Row, View, size};
use base64::Engine;
use std::fmt::Write;

const CSS: &str = "
:root{--ink:#1d2329;--dim:#5b6670;--line:#d5dade;--paper:#fff;--desk:#eceff1;--ok:#17683a;--bad:#a8231a;--warn:#8a5a00;--info:#23598c}
*{box-sizing:border-box}
body{margin:0;background:var(--desk);color:var(--ink);font:15px/1.5 system-ui,'Segoe UI',Roboto,'Liberation Sans',sans-serif}
main{max-width:60rem;margin:0 auto;padding:1.5rem 1rem 3rem}
section{background:var(--paper);border:1px solid var(--line);padding:1.5rem 2rem;margin-bottom:1rem}
h1{font-size:1.6rem;line-height:1.25;margin:0 0 1.25rem;overflow-wrap:anywhere}
h2{font-size:1rem;margin:1.75rem 0 .5rem}
p{margin:.25rem 0}
.check>summary{cursor:pointer;font-weight:600;font-size:1.05rem}
.ok>summary{color:var(--ok)}.bad>summary{color:var(--bad)}
.dim{color:var(--dim)}small,.dim{font-size:.87rem}
.pre{white-space:pre-line}
.check ul{list-style:none;padding:0;margin:.75rem 0 0}
.check li{border-top:1px solid var(--line);padding:.6rem 0}
.check code{display:block;color:var(--dim);font-size:.8rem;overflow-wrap:anywhere}
.error{color:var(--bad)}.warning{color:var(--warn)}.info{color:var(--info)}
.parties{display:grid;grid-template-columns:repeat(auto-fit,minmax(16rem,1fr));gap:0 2.5rem}
.parties p{margin:0;overflow-wrap:anywhere}.parties p:first-of-type{font-weight:600}
dl{display:grid;grid-template-columns:max-content 1fr;gap:.15rem 1.5rem;margin:0}
dt{color:var(--dim)}dd{margin:0;overflow-wrap:anywhere;white-space:pre-line}
.scroll{overflow-x:auto}
table{border-collapse:collapse;width:100%}
th{font-weight:600;font-size:.87rem;color:var(--dim);border-bottom:1px solid var(--ink)}
th,td{text-align:left;vertical-align:top;padding:.45rem .9rem .45rem 0}
th:last-child,td:last-child{padding-right:0}
td{border-bottom:1px solid var(--line)}
.n{text-align:right;white-space:nowrap;font-variant-numeric:tabular-nums}
.totals{width:auto;min-width:min(26rem,100%);margin-left:auto}
.totals td{border:0;padding-block:.15rem}
.totals .b td{font-weight:700;border-top:1px solid var(--ink)}
a{color:var(--info)}
@media(max-width:40rem){section{padding:1rem}dl{grid-template-columns:1fr}dd{margin-bottom:.4rem}}
@media print{body{background:none;font-size:10pt}main{max-width:none;padding:0}section{border:0;padding:0}.check{display:none}tr{break-inside:avoid}}
";

/// Beginn jeder erzeugten Datei; daran erkennt das CLI eigene Ausgaben.
pub const MARKER: &str = "<!DOCTYPE html><!-- erechnung -->";

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o += "&amp;",
            '<' => o += "&lt;",
            '>' => o += "&gt;",
            '"' => o += "&quot;",
            '\'' => o += "&#39;",
            c => o.push(c),
        }
    }
    o
}

fn rows(o: &mut String, r: &[Row]) {
    *o += "<dl>";
    for (l, v) in r {
        let _ = write!(o, "<dt>{}</dt><dd>{}</dd>", esc(l), esc(v));
    }
    *o += "</dl>";
}

fn download(o: &mut String, name: &str, mime: Option<&str>, data: &[u8], note: &str) {
    // Nur die nach EN 16931 zulässigen Typen; alles andere neutral, damit der Browser nichts ausführt.
    let mime = match mime {
        Some(
            m @ ("application/pdf"
            | "image/png"
            | "image/jpeg"
            | "text/csv"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.oasis.opendocument.spreadsheet"),
        ) => m,
        _ => "application/octet-stream",
    };
    let b = base64::engine::general_purpose::STANDARD.encode(data);
    let _ = write!(
        o,
        "<li><a download=\"{0}\" href=\"data:{mime};base64,{b}\">{0}</a> <span class=dim>{1}{2}</span></li>",
        esc(name),
        size(data.len()),
        esc(note)
    );
}

fn result(o: &mut String, r: &Report) {
    // Prüfergebnis: bei Fehlern gleich aufgeklappt
    let _ = write!(
        o,
        "<section><details class=\"check {}\"{}><summary>{}</summary><p class=dim>{}, {}</p><p class=dim>Geprüft: {}</p><ul>",
        if r.valid { "ok" } else { "bad" },
        if r.valid { "" } else { " open" },
        verdict(r),
        esc(&r.profile),
        r.syntax,
        esc(&r.performed.join("; "))
    );
    for f in &r.findings {
        let class = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        let _ = write!(
            o,
            "<li><strong class={class}>{}</strong> <strong>{}</strong> <span class=dim>{}</span><p>{}</p>",
            severity(f.severity),
            esc(&f.id),
            esc(&f.source),
            esc(&f.text)
        );
        for l in f.locations.iter().take(5) {
            let _ = write!(o, "<code>{}</code>", esc(l));
        }
        if f.count > 5 {
            let _ = write!(o, "<small>und {} weitere Stellen</small>", f.count - 5);
        }
        *o += "</li>";
    }
    *o += "</ul></details></section>";
}

/// Ohne `report` entsteht nur die Ansicht der Rechnung.
pub fn page(v: &View, inv: &Invoice, extra: &[(String, Vec<u8>)], report: Option<&Report>) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "{MARKER}<html lang=de><head><meta charset=utf-8><meta name=viewport content=\"width=device-width\">\
         <meta http-equiv=Content-Security-Policy content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <title>{}</title><style>{CSS}</style></head><body><main>",
        esc(&v.title)
    );
    if let Some(r) = report {
        result(&mut o, r);
    }
    let _ = write!(o, "<section><h1>{}</h1>", esc(&v.title));
    rows(&mut o, &v.facts);
    o += "<div class=parties>";
    for (h, l) in &v.parties {
        let _ = write!(o, "<div><h2>{h}</h2>");
        for x in l {
            let _ = write!(o, "<p>{}</p>", esc(x));
        }
        o += "</div>";
    }
    o += "</div>";
    if !v.notes.is_empty() {
        o += "<h2>Bemerkungen</h2>";
        for n in &v.notes {
            let _ = write!(o, "<p class=pre>{}</p>", esc(n));
        }
    }
    if !v.lines.is_empty() {
        o += "<h2>Positionen</h2><div class=scroll><table><thead><tr><th>Pos.<th>Bezeichnung<th class=n>Menge<th class=n>Preis<th class=n>USt.<th class=n>Netto</tr></thead><tbody>";
        for l in &v.lines {
            let _ = write!(
                o,
                "<tr><td>{}</td><td style=\"padding-left:{}rem\">{}",
                esc(&l.id),
                l.level.min(6),
                esc(&l.name)
            );
            for d in &l.details {
                let _ = write!(o, "<div class=\"dim pre\">{}</div>", esc(d));
            }
            let _ = write!(
                o,
                "</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td></tr>",
                esc(&l.quantity),
                esc(&l.price),
                esc(&l.tax),
                esc(&l.net)
            );
        }
        o += "</tbody></table></div>";
    }
    o += "<h2>Summen</h2><table class=totals>";
    for (l, x, b) in &v.totals {
        let c = if *b { " class=b" } else { "" };
        let _ = write!(o, "<tr{c}><td>{}</td><td class=n>{}</td></tr>", esc(l), esc(x));
    }
    o += "</table>";
    if !v.taxes.is_empty() {
        o += "<h2>Umsatzsteuer</h2><div class=scroll><table><thead><tr><th>Art<th class=n>Satz<th class=n>Grundlage<th class=n>Betrag</tr></thead><tbody>";
        for [n, rate, base, amount, why] in &v.taxes {
            let why = if why.is_empty() { String::new() } else { format!("<div class=dim>{}</div>", esc(why)) };
            let _ = write!(
                o,
                "<tr><td>{}{why}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td></tr>",
                esc(n),
                esc(rate),
                esc(base),
                esc(amount)
            );
        }
        o += "</tbody></table></div>";
    }
    if !v.payment.is_empty() {
        o += "<h2>Zahlung</h2>";
        rows(&mut o, &v.payment);
    }
    if !inv.attachments.is_empty() || !extra.is_empty() {
        o += "<h2>Anhänge</h2><ul>";
        for a in &inv.attachments {
            let note = a.description.as_ref().or(a.id.as_ref()).map_or(String::new(), |d| format!(", {d}"));
            let name = a.filename.as_deref().or(a.id.as_deref()).unwrap_or("unbenannt");
            match (&a.data, &a.url) {
                (Some(d), _) => download(&mut o, name, a.mime.as_deref(), d, &note),
                (None, Some(u)) if u.starts_with("https://") || u.starts_with("http://") => {
                    let _ = write!(o, "<li><a rel=noreferrer target=_blank href=\"{0}\">{0}</a> <span class=dim>{1}</span></li>", esc(u), esc(note.trim_start_matches(", ")));
                }
                (None, u) => {
                    let _ = write!(o, "<li>{}</li>", esc(u.as_deref().unwrap_or(name)));
                }
            }
        }
        for (n, d) in extra {
            download(&mut o, n, None, d, ", im PDF eingebettet");
        }
        o += "</ul>";
    }
    o += "</section></main></body></html>";
    o
}
