//! Zeilen für die Oberfläche. Alles aus Rechnungen geht durch `clean`.

use crate::{CheckRow, FieldRow, FileRow, FindingRow, Pair, PartyPair, PositionRow, TaxRow, TotalRow};
use erechnung::check::{Report, Severity, Status};
use erechnung::model::Invoice;
use erechnung::text;
use erechnung::view::{self, Row, View};
use slint::SharedString;
use std::collections::BTreeMap;

/// Mehr Positionen würden das Fenster träge machen; die HTML-Ansicht zeigt alle.
const MAX_POSITIONS: usize = 500;

pub fn clean(s: &str) -> SharedString {
    text::clean(s).into()
}

/// Einzeiliger Text
pub fn line(s: &str) -> SharedString {
    text::clean(s).replace('\n', " ").into()
}

pub fn verdict(r: &Report) -> (SharedString, i32) {
    (text::verdict(r).into(), if r.valid { 0 } else { 4 })
}

pub fn pairs(rows: &[Row]) -> Vec<Pair> {
    rows.iter().map(|(l, v)| Pair { label: clean(l), value: clean(v) }).collect()
}

pub fn parties(v: &View) -> Vec<PartyPair> {
    v.parties
        .chunks(2)
        .map(|c| {
            let get = |i: usize| c.get(i).map_or(Default::default(), |(t, l)| (SharedString::from(*t), clean(&l.join("\n"))));
            let ((left_title, left), (right_title, right)) = (get(0), get(1));
            PartyPair { left_title, left, right_title, right }
        })
        .collect()
}

pub fn positions(v: &View) -> (Vec<PositionRow>, SharedString) {
    let rows = v.lines.iter().take(MAX_POSITIONS).map(|l| PositionRow {
        id: clean(&l.id),
        name: clean(&l.name),
        details: clean(&l.details.join("\n")),
        level: l.level.min(6) as i32,
        quantity: clean(&l.quantity),
        price: clean(&l.price),
        tax: clean(&l.tax),
        net: clean(&l.net),
    });
    let more = match v.lines.len().saturating_sub(MAX_POSITIONS) {
        0 => SharedString::new(),
        n => format!("{n} weitere Positionen werden hier nicht angezeigt. „Als HTML speichern“ zeigt alle.").into(),
    };
    (rows.collect(), more)
}

pub fn totals(v: &View) -> Vec<TotalRow> {
    v.totals.iter().map(|(l, x, bold)| TotalRow { label: clean(l), value: clean(x), bold: *bold }).collect()
}

pub fn taxes(v: &View) -> Vec<TaxRow> {
    v.taxes
        .iter()
        .map(|[name, rate, base, amount, why]| TaxRow { name: clean(name), rate: clean(rate), base: clean(base), amount: clean(amount), why: clean(why) })
        .collect()
}

/// Anhänge der Rechnung, danach die übrigen im PDF eingebetteten Dateien
pub fn files(inv: &Invoice, extra: &[(String, Vec<u8>)]) -> Vec<FileRow> {
    let own = inv.attachments.iter().map(|a| {
        let name = a.filename.as_deref().or(a.id.as_deref()).unwrap_or("unbenannt");
        let size = a.data.as_ref().map(|d| view::size(d.len()));
        let note: Vec<String> = size.into_iter().chain(a.description.clone()).chain(a.url.clone()).collect();
        FileRow { name: line(name), note: line(&note.join(", ")), stored: a.data.is_some() }
    });
    let extra = extra.iter().map(|(n, d)| FileRow { name: line(n), note: format!("{}, im PDF eingebettet", view::size(d.len())).into(), stored: true });
    own.chain(extra).collect()
}

/// Name und Inhalt zu einer Zeile aus `files`
pub fn file(inv: &Invoice, extra: &[(String, Vec<u8>)], index: usize) -> Option<(String, Vec<u8>)> {
    match inv.attachments.get(index) {
        Some(a) => Some((a.filename.clone().or(a.id.clone()).unwrap_or_default(), a.data.clone()?)),
        None => extra.get(index - inv.attachments.len()).cloned(),
    }
}

pub fn findings(r: &Report) -> Vec<FindingRow> {
    r.findings
        .iter()
        .map(|f| {
            let mut places: Vec<String> = f.locations.iter().take(5).cloned().collect();
            if f.count > 5 {
                places.push(format!("und {} weitere Stellen", f.count - 5));
            }
            FindingRow {
                level: match f.severity {
                    Severity::Error => 4,
                    Severity::Warning => 3,
                    Severity::Info => 1,
                },
                severity: text::severity(f.severity).into(),
                id: line(&f.id),
                source: line(&f.source),
                text: clean(&f.text),
                places: clean(&places.join("\n")),
            }
        })
        .collect()
}

fn status(s: Status) -> (&'static str, i32) {
    match s {
        Status::Error => ("Fehler", 4),
        Status::Warning => ("Warnung", 3),
        Status::Info => ("Hinweis", 1),
        Status::Unchecked => ("nicht geprüft", 2),
        Status::Passed => ("bestanden", 0),
        Status::NotApplicable => ("nicht zutreffend", 2),
    }
}

/// Prüfungen nach Herkunft gruppiert. `filter` ist die Stelle in der Auswahlliste der Oberfläche.
pub fn checks(r: &Report, filter: i32, search: &str) -> Vec<CheckRow> {
    let word = search.trim().to_lowercase();
    let mut sources: Vec<&str> = vec![];
    for c in &r.checks {
        if !sources.contains(&c.source.as_str()) {
            sources.push(&c.source);
        }
    }
    let mut out = vec![];
    for s in sources {
        let all: Vec<_> = r.checks.iter().filter(|c| c.source == s).collect();
        let mut rows: Vec<_> = all
            .iter()
            .filter(|c| match filter {
                0 => c.status != Status::NotApplicable,
                1 => matches!(c.status, Status::Error | Status::Warning | Status::Info),
                2 => c.status == Status::Passed,
                3 => c.status == Status::NotApplicable,
                _ => true,
            })
            .filter(|c| word.is_empty() || format!("{} {}", c.id, c.text).to_lowercase().contains(&word))
            .collect();
        if rows.is_empty() {
            continue;
        }
        rows.sort_by_key(|c| c.status);
        let mut counts: BTreeMap<Status, usize> = BTreeMap::new();
        for c in &all {
            *counts.entry(c.status).or_default() += 1;
        }
        let sums: Vec<String> = counts.iter().map(|(s, n)| format!("{n} {}", status(*s).0)).collect();
        out.push(CheckRow { header: true, id: line(s), text: sums.join(", ").into(), ..Default::default() });
        out.extend(rows.into_iter().map(|c| {
            let (name, level) = status(c.status);
            CheckRow { header: false, level, status: name.into(), id: line(&c.id), text: line(&c.text) }
        }));
    }
    out
}

/// Fehlende Angaben, die sich bei der Reparatur einsetzen lassen
pub fn missing(inv: &Invoice, values: &BTreeMap<String, String>) -> Vec<FieldRow> {
    [
        ("BT-10", "Leitweg-ID oder Käuferreferenz", "04011000-12345-34", &inv.buyer_reference),
        ("BT-34", "Elektronische Adresse des Verkäufers", "rechnung@example.com", &inv.seller.endpoint),
        ("BT-49", "Elektronische Adresse des Käufers", "eingang@example.com oder 0204:991-12345-67", &inv.buyer.endpoint),
    ]
    .into_iter()
    .filter(|x| x.3.is_none())
    .map(|(id, label, example, _)| FieldRow { id: id.into(), label: label.into(), example: example.into(), value: values.get(id).map_or(SharedString::new(), Into::into) })
    .collect()
}
