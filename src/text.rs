//! Ausgabe im Terminal

use crate::check::{Report, Severity, Status};
use crate::model::{Attachment, Invoice};
use crate::view::{View, size};
use std::fmt::Write;

pub struct Style {
    pub color: bool,
    pub width: usize,
    /// Lange Zeilen der Prüfliste kürzen; beim Umleiten in eine Datei bleibt der Text vollständig.
    pub cut: bool,
}

impl Style {
    fn paint(&self, code: &str, s: &str) -> String {
        if self.color { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
    fn bold(&self, s: &str) -> String {
        self.paint("1", s)
    }
    fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }
}

/// Entfernt Steuerzeichen, damit Rechnungsinhalte das Terminal nicht fernsteuern können.
pub fn clean(s: &str) -> String {
    let bidi = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    s.chars().filter(|c| *c == '\n' || !(c.is_control() || bidi(*c))).collect()
}

fn len(s: &str) -> usize {
    s.chars().count()
}

fn pad(s: &str, w: usize) -> String {
    format!("{s}{}", " ".repeat(w.saturating_sub(len(s))))
}

fn lpad(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(len(s))))
}

fn wrap(s: &str, width: usize) -> Vec<String> {
    let width = width.max(10);
    let mut out = vec![];
    for para in clean(s).lines() {
        let mut cur = String::new();
        for w in para.split_whitespace() {
            let mut w: Vec<char> = w.chars().collect();
            if !cur.is_empty() && len(&cur) + 1 + w.len() > width {
                out.push(std::mem::take(&mut cur));
            }
            while w.len() > width {
                out.push(w.drain(..width).collect());
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.extend(w);
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}

pub fn invoice(v: &View, inv: &Invoice, extra: &[(String, Vec<u8>)], st: &Style) -> String {
    let w = st.width;
    let mut o = String::new();
    let head = |o: &mut String, t: &str| {
        let _ = writeln!(o, "\n{}\n{}", st.bold(t), st.dim(&"─".repeat(w)));
    };
    let _ = writeln!(o, "{}", st.bold(&clean(&v.title)));
    let rows = |o: &mut String, rows: &[(String, String)]| {
        let lw = rows.iter().map(|r| len(&r.0)).max().unwrap_or(0) + 2;
        for (l, x) in rows {
            for (i, part) in wrap(x, w.saturating_sub(lw)).into_iter().enumerate() {
                let l = pad(if i == 0 { l } else { "" }, lw);
                let _ = writeln!(o, "{}{part}", st.dim(&l));
            }
        }
    };
    let _ = writeln!(o);
    rows(&mut o, &v.facts);

    // Beteiligte paarweise nebeneinander
    let col = (w - 4) / 2;
    for pair in v.parties.chunks(2) {
        let _ = writeln!(o);
        let cols: Vec<Vec<String>> =
            pair.iter().map(|p| p.1.iter().flat_map(|l| wrap(l, col)).collect()).collect();
        let h: Vec<String> = pair.iter().map(|p| st.bold(&pad(p.0, col))).collect();
        let _ = writeln!(o, "{}", h.join("    ").trim_end());
        for i in 0..cols.iter().map(Vec::len).max().unwrap_or(0) {
            let l: Vec<String> = cols.iter().map(|c| pad(c.get(i).map_or("", |s| s), col)).collect();
            let _ = writeln!(o, "{}", l.join("    ").trim_end());
        }
    }

    if !v.notes.is_empty() {
        head(&mut o, "Bemerkungen");
        for l in v.notes.iter().flat_map(|n| wrap(n, w)) {
            let _ = writeln!(o, "{l}");
        }
    }

    if !v.lines.is_empty() {
        head(&mut o, "Positionen");
        let max = |f: &dyn Fn(&crate::view::LineView) -> usize, min: usize| v.lines.iter().map(f).max().unwrap_or(0).max(min);
        let (wi, wq, wp, wt, wn) = (
            max(&|l| len(&clean(&l.id)), 4).min(10),
            max(&|l| len(&clean(&l.quantity)), 5).min(16),
            max(&|l| len(&clean(&l.price)), 6).min(20),
            max(&|l| len(&l.tax), 4).min(8),
            max(&|l| len(&clean(&l.net)), 6),
        );
        let wd = w.saturating_sub(wi + wq + wp + wt + wn + 10).max(16);
        let row = |c: [&str; 6]| {
            format!(
                "{}  {}  {}  {}  {}  {}",
                pad(c[0], wi),
                pad(c[1], wd),
                lpad(c[2], wq),
                lpad(c[3], wp),
                lpad(c[4], wt),
                lpad(c[5], wn)
            )
        };
        let _ = writeln!(o, "{}", st.dim(&row(["Pos.", "Bezeichnung", "Menge", "Preis", "USt.", "Netto"])));
        for l in &v.lines {
            let ind = "  ".repeat(l.level.min(6));
            let name = wrap(&l.name, wd.saturating_sub(ind.len()));
            let first = format!("{ind}{}", name.first().map_or("", |s| s));
            let (id, q, p, t, n) = (clean(&l.id), clean(&l.quantity), clean(&l.price), clean(&l.tax), clean(&l.net));
            let _ = writeln!(o, "{}", row([&id, &first, &q, &p, &t, &n]));
            for x in name.iter().skip(1) {
                let _ = writeln!(o, "{}  {ind}{x}", " ".repeat(wi));
            }
            for x in l.details.iter().flat_map(|d| wrap(d, w.saturating_sub(wi + 4 + ind.len()))) {
                let _ = writeln!(o, "{}  {ind}{}", " ".repeat(wi), st.dim(&x));
            }
        }
    }

    head(&mut o, "Summen");
    let ww = v.totals.iter().map(|t| len(&t.1)).max().unwrap_or(0);
    for (l, x, bold) in &v.totals {
        let l: String = clean(l).replace('\n', " ").chars().take(w.saturating_sub(ww + 2)).collect();
        let s = format!("{}{}", pad(&l, w.saturating_sub(ww)), lpad(&clean(x), ww));
        let _ = writeln!(o, "{}", if *bold { st.bold(&s) } else { s });
    }
    if !v.taxes.is_empty() {
        head(&mut o, "Umsatzsteuer");
        for [name, rate, base, amount, why] in &v.taxes {
            let _ = writeln!(o, "{}", clean(&format!("{name} {rate} auf {base}: {amount}")).replace('\n', " "));
            for l in wrap(why, w - 2) {
                let _ = writeln!(o, "  {}", st.dim(&l));
            }
        }
    }
    if !v.payment.is_empty() {
        head(&mut o, "Zahlung");
        rows(&mut o, &v.payment);
    }
    if !inv.attachments.is_empty() || !extra.is_empty() {
        head(&mut o, "Anhänge");
        for a in &inv.attachments {
            for l in wrap(&attachment(a), w) {
                let _ = writeln!(o, "{l}");
            }
        }
        for (n, d) in extra {
            let _ = writeln!(o, "{} ({}, im PDF)", clean(n), size(d.len()));
        }
    }
    o
}

pub fn attachment(a: &Attachment) -> String {
    let mut s = a.filename.clone().or(a.url.clone()).or(a.id.clone()).unwrap_or_else(|| "unbenannt".into());
    if let Some(n) = a.size {
        s += &format!(" ({})", size(n));
    }
    if let Some(d) = a.description.as_ref().or(a.id.as_ref()).filter(|d| !s.starts_with(d.as_str())) {
        s += &format!(" – {d}");
    }
    s
}

pub fn severity(s: Severity) -> &'static str {
    match s {
        Severity::Error => "Fehler",
        Severity::Warning => "Warnung",
        Severity::Info => "Hinweis",
    }
}

pub fn verdict(r: &Report) -> String {
    let count = |s, one: &str, many: &str| match r.count(s) {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let parts: Vec<String> = [
        count(Severity::Error, "Fehler", "Fehler"),
        count(Severity::Warning, "Warnung", "Warnungen"),
        count(Severity::Info, "Hinweis", "Hinweise"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let v = if r.valid { "Gültig" } else { "Ungültig" };
    if parts.is_empty() { v.into() } else { format!("{v}: {}", parts.join(", ")) }
}

pub fn report(r: &Report, st: &Style, short: bool) -> String {
    let mut o = String::new();
    let v = verdict(r);
    let _ = writeln!(o, "{}", st.paint(if r.valid { "1;32" } else { "1;31" }, &v));
    let _ = writeln!(o, "{}", clean(&format!("{}, {}", r.profile, r.syntax)));
    if short {
        return o;
    }
    let _ = writeln!(o, "{}", st.dim(&format!("Geprüft: {}", r.performed.join("; "))));
    for f in &r.findings {
        let color = match f.severity {
            Severity::Error => "31",
            Severity::Warning => "33",
            Severity::Info => "36",
        };
        let _ = writeln!(o, "\n{} {} {}", st.paint(color, severity(f.severity)), st.bold(&clean(&f.id)), st.dim(&f.source));
        for l in wrap(&f.text, st.width - 2) {
            let _ = writeln!(o, "  {l}");
        }
        for l in f.locations.iter().take(5) {
            let _ = writeln!(o, "  {}", st.dim(&format!("bei {}", clean(l))));
        }
        if f.count > 5 {
            let _ = writeln!(o, "  {}", st.dim(&format!("und {} weitere Stellen", f.count - 5)));
        }
    }
    o
}

/// Liste aller Prüfungen, je Prüfung eine Zeile
pub fn checks(r: &Report, st: &Style) -> String {
    const ALL: [(Status, &str, &str); 6] = [
        (Status::Error, "Fehler", "31"),
        (Status::Warning, "Warnung", "33"),
        (Status::Info, "Hinweis", "36"),
        (Status::Unchecked, "nicht geprüft", "36"),
        (Status::Passed, "bestanden", "32"),
        (Status::NotApplicable, "nicht zutreffend", "2"),
    ];
    let mut o = String::new();
    let _ = writeln!(o, "\n{}", st.bold("Alle Prüfungen"));
    let mut sources: Vec<&str> = vec![];
    for c in &r.checks {
        if !sources.contains(&c.source.as_str()) {
            sources.push(&c.source);
        }
    }
    for s in sources {
        let group: Vec<_> = r.checks.iter().filter(|c| c.source == s).collect();
        let sums: Vec<String> = ALL
            .iter()
            .map(|(k, name, _)| (group.iter().filter(|c| c.status == *k).count(), name))
            .filter(|(n, _)| *n > 0)
            .map(|(n, name)| format!("{n} {name}"))
            .collect();
        let _ = writeln!(o, "\n{} {}", st.bold(s), st.dim(&format!("({})", sums.join(", "))));
        let wi = group.iter().map(|c| len(&clean(&c.id))).max().unwrap_or(0).min(28);
        for (k, name, color) in ALL {
            for c in group.iter().filter(|c| c.status == k) {
                let mut t = clean(&c.text).replace('\n', " ");
                let room = st.width.saturating_sub(16 + 2 + wi.max(len(&c.id)) + 2).max(10);
                if st.cut && len(&t) > room {
                    t = t.chars().take(room - 1).chain(['…']).collect();
                }
                let _ = writeln!(o, "{}  {}  {t}", st.paint(color, &pad(name, 16)), pad(&clean(&c.id), wi));
            }
        }
    }
    o
}
