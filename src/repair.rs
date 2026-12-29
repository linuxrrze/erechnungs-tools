//! Behebt formale Fehler in einer Kopie der Rechnung.
//!
//! Grundsätze: Beträge und Inhalte bleiben gleich, nichts wird erfunden. Jeder Schritt wird nur übernommen,
//! wenn die Rechnung danach weniger Beanstandungen und keine neuen Fehler hat. Signierte Rechnungen werden
//! nicht angefasst, weil jede Änderung die Signatur zerstört.

use crate::check::{self, Report, Severity};
use crate::input::{self, Input, Syntax};
use crate::model;
use crate::xpath::{XNode, parse_date, parse_decimal};
use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document as Pdf, Object, ObjectId, Stream, dictionary};
use regex::Regex;
use roxmltree::Document;
use std::collections::HashSet;
use std::ops::Range;

pub struct Repaired {
    /// Inhalt der neuen Datei, im selben Format wie die Eingabe
    pub file: Vec<u8>,
    pub changes: Vec<String>,
    /// Fehlt, wenn sich das Original gar nicht prüfen ließ
    pub before: Option<Report>,
    pub after: Report,
}

const CBC: &str = "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2";
/// Vorgabe der XRechnung und von Peppol für den Geschäftsprozess (BT-23)
const PROCESS: &str = "urn:fdc:peppol.eu:2017:poacc:billing:01:1.0";

/// Ersetzungen im Quelltext und ihre Beschreibung
#[derive(Default)]
struct Edits {
    edits: Vec<(Range<usize>, String)>,
    notes: Vec<String>,
}

impl Edits {
    fn add(&mut self, r: Range<usize>, new: impl Into<String>, note: impl Into<String>) {
        self.edits.push((r, new.into()));
        self.notes.push(note.into());
    }

    fn apply(mut self, src: &str) -> (String, Vec<String>) {
        self.edits.sort_by_key(|e| (e.0.start, e.0.end));
        let mut out = String::with_capacity(src.len());
        let mut pos = 0;
        for (r, new) in self.edits {
            // Verschachtelte Änderungen kommen nicht vor; zur Sicherheit gilt die äußere.
            if r.start < pos {
                continue;
            }
            out += &src[pos..r.start];
            out += &new;
            pos = r.end;
        }
        out += &src[pos..];
        // Gleichartige Änderungen zusammenfassen
        let mut notes: Vec<(String, usize)> = vec![];
        for n in self.notes {
            match notes.iter_mut().find(|x| x.0 == n) {
                Some(x) => x.1 += 1,
                None => notes.push((n, 1)),
            }
        }
        (out, notes.into_iter().map(|(n, c)| if c > 1 { format!("{n} ({c}-mal)") } else { n }).collect())
    }
}

type Step = fn(&Ctx) -> Edits;

struct Ctx<'a> {
    doc: &'a Document<'a>,
    syntax: Syntax,
    guideline: String,
    set: &'a [(String, String)],
}

pub fn repair(bytes: &[u8], set: &[(String, String)]) -> Result<Repaired> {
    if let Some((k, _)) = set.iter().find(|(k, _)| !matches!(k.as_str(), "BT-10" | "BT-34" | "BT-49")) {
        bail!("{k} lässt sich nicht setzen; möglich sind BT-10, BT-34 und BT-49");
    }
    let input = input::parse(bytes)?;
    if input.xml.contains('\u{FFFD}') {
        bail!("Die Datei enthält unlesbare Zeichen; der ursprüngliche Text ist nicht mehr feststellbar");
    }
    let mut changes = vec![];
    let mut xml = input.xml.clone();
    if Document::parse(&xml).is_err() {
        let (fixed, notes) = well_formed(&xml);
        if let Err(e) = Document::parse(&fixed) {
            bail!("XML ist nicht wohlgeformt und nicht zu retten: {e}");
        }
        (xml, changes) = (fixed, notes);
    }
    let before = examine(&input).ok();
    if input.pdf.as_ref().is_some_and(|p| !p.signatures.is_empty())
        || Document::parse(&xml)?.descendants().any(|n| n.has_tag_name(("http://www.w3.org/2000/09/xmldsig#", "Signature")))
    {
        bail!("Die Rechnung ist signiert; jede Änderung würde die Signatur zerstören");
    }
    if input.encoding_errors {
        changes.push("Zeichenkodierung einheitlich auf UTF-8 gesetzt".into());
    }

    // Die Kodierung spielt ab hier keine Rolle mehr, geschrieben wird UTF-8.
    let plain = |xml: &str| Input { xml: xml.into(), pdf: None, encoding_errors: false, raw: vec![] };
    let mut report = examine(&plain(&xml))?;
    if !set.is_empty() {
        let (new, notes) = run(&xml, supplied, set)?;
        if notes.len() < set.len() {
            bail!("Mindestens eine der Angaben ist in der Rechnung schon enthalten oder hat dort keinen Platz; vorhandene Angaben werden nicht ersetzt");
        }
        (xml, _) = run(&new, order, set)?;
        changes.extend(notes);
        report = examine(&plain(&xml))?;
    }
    // Die letzte Angabe: Der Schritt fügt Elemente ein, die danach an die richtige Stelle rücken müssen.
    let steps: [(Step, bool); 11] = [
        (order, false),
        (spaces, false),
        (upper_case, false),
        (dates, false),
        (decimals, false),
        (zeros, false),
        (iban, false),
        (empty, false),
        (currency, false),
        (email_scheme, false),
        (process, true),
    ];
    for (step, inserts) in steps {
        let (new, mut notes) = run(&xml, step, set)?;
        if notes.is_empty() {
            continue;
        }
        let new = if inserts { run(&new, order, set)?.0 } else { new };
        let Ok(r) = examine(&plain(&new)) else { continue };
        if improves(&report, &r) {
            changes.append(&mut notes);
            (xml, report) = (new, r);
        }
    }

    let xml = with_declaration(&xml);
    let file = match &input.pdf {
        None => xml.into_bytes(),
        Some(_) => {
            let (file, notes) = pdf(bytes, &input, &xml, !changes.is_empty(), before.as_ref())?;
            changes.extend(notes);
            file
        }
    };
    if changes.is_empty() {
        let after = examine(&input)?;
        return Ok(Repaired { file: bytes.to_vec(), changes, before, after });
    }
    let after = examine(&input::parse(&file).context("Die reparierte Datei ist nicht lesbar")?)?;
    Ok(Repaired { file, changes, before, after })
}

fn examine(i: &Input) -> Result<Report> {
    Ok(check::examine(i, None)?.report)
}

fn run(xml: &str, step: Step, set: &[(String, String)]) -> Result<(String, Vec<String>)> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    let syntax = input::detect(root)?;
    let guideline = model::read(root, syntax).guideline.unwrap_or_default();
    Ok(step(&Ctx { doc: &doc, syntax, guideline, set }).apply(xml))
}

fn improves(old: &Report, new: &Report) -> bool {
    let sum = |r: &Report, s| r.findings.iter().filter(|f| f.severity == s).map(|f| f.count).sum::<usize>();
    let errors = |r: &Report| -> HashSet<(String, String)> {
        let e = r.findings.iter().filter(|f| f.severity == Severity::Error);
        e.map(|f| (f.source.clone(), f.id.clone())).collect()
    };
    let score = |r: &Report| (sum(r, Severity::Error), sum(r, Severity::Warning));
    score(new) < score(old) && errors(new).is_subset(&errors(old))
}

/// Behebt, was schon das Lesen verhindert.
fn well_formed(xml: &str) -> (String, Vec<String>) {
    let mut notes = vec![];
    let mut s = xml.to_string();
    let t = s.trim_start();
    if t.len() < s.len() && t.starts_with("<?xml") {
        s = t.to_string();
        notes.push("Leerraum vor dem XML entfernt".to_string());
    }
    let clean: String = s.chars().filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r' | '\u{80}'..)).collect();
    if clean.len() < s.len() {
        s = clean;
        notes.push("Unzulässige Steuerzeichen entfernt".into());
    }
    let entity = Regex::new(r"^&(amp|lt|gt|quot|apos|#[0-9]+|#x[0-9A-Fa-f]+);").expect("fester Ausdruck");
    let mut out = String::with_capacity(s.len());
    let mut count = 0;
    let mut cdata = false;
    for (i, c) in s.char_indices() {
        cdata = if cdata { !s[i..].starts_with("]]>") } else { s[i..].starts_with("<![CDATA[") };
        out.push(c);
        if c == '&' && !cdata && !entity.is_match(&s[i..]) {
            out += "amp;";
            count += 1;
        }
    }
    if count > 0 {
        notes.push(format!("Kaufmännisches Und (&) richtig kodiert ({count}-mal)"));
    }
    (out, notes)
}

fn with_declaration(xml: &str) -> String {
    let body = match xml.split_once("?>") {
        Some((d, rest)) if d.trim_start().starts_with("<?xml ") => rest,
        _ => xml,
    };
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{}{body}", if body.starts_with(['\n', '\r']) { "" } else { "\n" })
}

// -------------------------------------------------------------------- Schritte

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Elemente der Rechnung ohne Erweiterungen
fn elements<'a>(c: &Ctx<'a>) -> impl Iterator<Item = XNode<'a>> {
    let mut end = 0;
    c.doc.root().descendants().filter(move |n| {
        if n.tag_name().name() == "UBLExtensions" {
            end = end.max(n.range().end);
        }
        n.is_element() && n.range().start >= end
    })
}

/// Elemente, die nur Text enthalten, mit Bereich und Wert
fn leaves<'a>(c: &Ctx<'a>) -> impl Iterator<Item = (XNode<'a>, Range<usize>, &'a str)> {
    elements(c).filter_map(|n| {
        let t = n.first_child().filter(|t| t.is_text() && t.next_sibling().is_none())?;
        Some((n, t.range(), t.text()?))
    })
}

fn name<'a>(n: &XNode<'a>) -> &'a str {
    n.tag_name().name()
}

fn is_number(n: &XNode) -> bool {
    ["Amount", "Percent", "Quantity", "Numeric"].iter().any(|s| name(n).ends_with(s))
}

fn is_date(n: &XNode) -> bool {
    n.tag_name().namespace() == Some(CBC) && name(n).ends_with("Date") || name(n) == "DateTimeString"
}

fn order(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let Ok(schema) = check::schema_for(c.syntax, &c.guideline) else { return e };
    let moves = schema.reorder(c.doc.root_element());
    if moves.is_empty() {
        return e;
    }
    /// Schreibt ein Element neu; Text zwischen den Kindern bleibt an seinem Platz.
    fn write(src: &str, n: XNode, moves: &[(XNode, Vec<XNode>)], out: &mut String) {
        let old: Vec<XNode> = n.children().filter(|x| x.is_element()).collect();
        let new = moves.iter().find(|m| m.0 == n).map_or(&old, |m| &m.1);
        let mut pos = n.range().start;
        for (a, b) in old.iter().zip(new) {
            *out += &src[pos..a.range().start];
            write(src, *b, moves, out);
            pos = a.range().end;
        }
        *out += &src[pos..n.range().end];
    }
    let root = c.doc.root_element();
    let mut out = String::new();
    write(c.doc.input_text(), root, &moves, &mut out);
    e.edits.push((root.range(), out));
    e.notes = moves.iter().map(|m| format!("Reihenfolge der Angaben in {} berichtigt", name(&m.0))).collect();
    e
}

/// Leerraum um Codes, Kennungen, Zahlen und Daten
fn spaces(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    for (n, r, v) in leaves(c) {
        let kind = is_number(&n) || is_date(&n) || ["ID", "Code"].iter().any(|s| name(&n).ends_with(s));
        if kind && v.trim() != v && !v.trim().is_empty() {
            e.add(r, escape(v.trim()), format!("Leerraum um {} entfernt", name(&n)));
        }
    }
    e
}

/// Länder- und Währungscodes
fn upper_case(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let code = |v: &str, len: usize| {
        let t = v.trim();
        (t.len() == len && t.bytes().all(|b| b.is_ascii_alphabetic()) && t != t.to_uppercase()).then(|| t.to_uppercase())
    };
    for (n, r, v) in leaves(c) {
        let parent = n.parent().map_or("", |p| p.tag_name().name());
        let new = match name(&n) {
            "CountryID" => code(v, 2),
            "IdentificationCode" if parent == "Country" => code(v, 2),
            x if x.ends_with("CurrencyCode") => code(v, 3),
            _ => None,
        };
        if let Some(new) = new {
            e.add(r, &new, format!("{}: „{}“ → „{new}“", name(&n), v.trim()));
        }
    }
    for a in elements(c).flat_map(|n| n.attributes()).filter(|a| a.name() == "currencyID") {
        if let Some(new) = code(a.value(), 3) {
            e.add(a.range_value(), &new, format!("currencyID: „{}“ → „{new}“", a.value()));
        }
    }
    e
}

/// Datum in einer eindeutigen, aber falschen Schreibweise
fn dates(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let german = Regex::new(r"^(\d{1,2})\.(\d{1,2})\.(\d{4})$").expect("fester Ausdruck");
    let iso = Regex::new(r"^(\d{4})-(\d{2})-(\d{2})(?:[T ]\d{2}:\d{2}.*|Z)?$").expect("fester Ausdruck");
    let compact = Regex::new(r"^(\d{4})(\d{2})(\d{2})$").expect("fester Ausdruck");
    for (n, r, v) in leaves(c).filter(|x| is_date(&x.0)) {
        let t = v.trim();
        let cii = name(&n) == "DateTimeString";
        if cii && n.attribute("format").is_some_and(|f| f != "102") {
            continue;
        }
        let part = |x: &regex::Captures, i: usize| x[i].parse::<u32>().unwrap_or(0);
        let ymd = if let Some(x) = german.captures(t) {
            (part(&x, 3), part(&x, 2), part(&x, 1))
        } else if let Some(x) = iso.captures(t).or_else(|| compact.captures(t)) {
            (part(&x, 1), part(&x, 2), part(&x, 3))
        } else {
            continue;
        };
        let long = format!("{:04}-{:02}-{:02}", ymd.0, ymd.1, ymd.2);
        if parse_date(&long).is_none() {
            continue;
        }
        let new = if cii { long.replace('-', "") } else { long };
        if new != v {
            e.add(r, &new, format!("{}: Datum „{t}“ → „{new}“", n.parent().filter(|_| cii).map_or(name(&n), |p| name_of(p))));
        }
        if cii && n.attribute("format").is_none() {
            let at = n.range().start + 1 + qname(&n).len();
            e.add(at..at, " format=\"102\"", "Datumsformat 102 angegeben");
        }
    }
    e
}

fn name_of(n: XNode<'_>) -> &str {
    n.tag_name().name()
}

/// Name im Quelltext, mit Präfix
fn qname<'a>(n: &XNode<'a>) -> &'a str {
    let s = &n.document().input_text()[n.range().start + 1..];
    &s[..s.find(|c: char| c.is_whitespace() || c == '/' || c == '>').unwrap_or(0)]
}

/// Zahlen mit Dezimalkomma. „1,234“ ist mehrdeutig und bleibt stehen.
fn decimals(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let german = Regex::new(r"^-?(\d{1,3}(\.\d{3})+,\d+|\d+,(\d{1,2}|\d{4,}))$").expect("fester Ausdruck");
    let english = Regex::new(r"^-?\d{1,3}(,\d{3})+\.\d+$").expect("fester Ausdruck");
    for (n, r, v) in leaves(c).filter(|x| is_number(&x.0)) {
        let t = v.trim();
        let new = if german.is_match(t) {
            t.replace('.', "").replace(',', ".")
        } else if english.is_match(t) {
            t.replace(',', "")
        } else {
            continue;
        };
        e.add(r, &new, format!("{}: „{t}“ → „{new}“", name(&n)));
    }
    e
}

/// Überzählige Nullen: 12.3400 → 12.34
fn zeros(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    for (n, r, v) in leaves(c) {
        // Preise dürfen mehr Stellen haben.
        if !name(&n).ends_with("Amount") || matches!(name(&n), "PriceAmount" | "ChargeAmount") {
            continue;
        }
        let t = v.trim();
        let Some((int, frac)) = t.split_once('.') else { continue };
        if frac.len() > 2 && frac.is_char_boundary(2) && frac[2..].bytes().all(|b| b == b'0') && parse_decimal(t).is_ok() {
            e.add(r, format!("{int}.{}", &frac[..2]), "Überzählige Nullen hinter dem Komma entfernt");
        }
    }
    e
}

fn iban(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let form = Regex::new(r"^[A-Z]{2}\d{2}[A-Z0-9]{11,30}$").expect("fester Ausdruck");
    for (n, r, v) in leaves(c) {
        let parent = n.parent().map_or("", name_of);
        if name(&n) == "IBANID" || name(&n) == "ID" && matches!(parent, "PayeeFinancialAccount" | "PayerFinancialAccount") {
            let new: String = v.split_whitespace().collect::<String>().to_uppercase();
            if new != v && form.is_match(&new) {
                e.add(r, &new, format!("IBAN ohne Leerzeichen geschrieben: {new}"));
            }
        }
    }
    e
}

/// Leere Elemente sagen nichts aus, sind aber verboten.
fn empty(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let root = c.doc.root_element();
    let all: Vec<XNode> = elements(c).filter(|n| *n != root).collect();
    // Von innen nach außen, damit jedes Element nur seine direkten Kinder ansehen muss
    let mut blank = HashSet::new();
    for n in all.iter().rev() {
        // Ein Dateiname ist eine Angabe, auch wenn der Anhang fehlt. Der Lieferblock ist in CII selbst leer Pflicht.
        let keeps = n.attributes().any(|a| matches!(a.name(), "filename" | "mimeCode"))
            || matches!(name(n), "ApplicableHeaderTradeDelivery" | "ApplicableSupplyChainTradeDelivery");
        let nothing = |c: XNode| {
            if c.is_element() { blank.contains(&c.id()) } else { !c.is_text() || c.text().unwrap_or("").trim().is_empty() }
        };
        if !keeps && n.children().all(nothing) {
            blank.insert(n.id());
        }
    }
    // Das äußerste leere Element genügt.
    for n in all.iter().filter(|n| blank.contains(&n.id()) && !n.parent().is_some_and(|p| blank.contains(&p.id()))) {
        e.add(n.range(), "", format!("Leeres Element {} entfernt", name(n)));
    }
    e
}

/// CII: Die Währung steht einmal im Kopf; an den Beträgen ist sie bis auf die Steuersumme unzulässig.
fn currency(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    if c.syntax != Syntax::Cii {
        return e;
    }
    let head = leaves(c).find(|x| name(&x.0) == "InvoiceCurrencyCode").map(|x| x.2.trim());
    for n in elements(c).filter(|n| name(n) != "TaxTotalAmount") {
        for a in n.attributes().filter(|a| a.name() == "currencyID" && Some(a.value()) == head) {
            // Den Leerraum vor dem Attribut mit entfernen
            let start = a.range().start - 1;
            e.add(start..a.range().end, "", "Überflüssige Währungsangabe an Beträgen entfernt (gleich der Rechnungswährung)");
        }
    }
    e
}

/// Elektronische Adressen, die eindeutig E-Mail-Adressen sind
fn email_scheme(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    for (n, _, v) in leaves(c) {
        let uri = name(&n) == "URIID" && n.parent().map_or("", name_of) == "URIUniversalCommunication";
        if !(name(&n) == "EndpointID" || uri) || !is_email(v.trim()) || n.attribute("schemeID") == Some("EM") {
            continue;
        }
        let note = format!("Elektronische Adresse {} als E-Mail gekennzeichnet (EM)", v.trim());
        match n.attributes().find(|a| a.name() == "schemeID") {
            Some(a) => e.add(a.range_value(), "EM", note),
            None => {
                let at = n.range().start + 1 + qname(&n).len();
                e.add(at..at, " schemeID=\"EM\"", note);
            }
        }
    }
    e
}

fn is_email(s: &str) -> bool {
    s.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !s.contains(char::is_whitespace) && !b.contains('@'))
}

/// Öffnender und schließender Tag im Namensraum `ns`, passend zu den Präfixen an der Einfügestelle
fn tags(at: XNode, ns: &str, local: &str, attrs: &str) -> (String, String) {
    match at.lookup_prefix(ns) {
        Some(p) if !p.is_empty() => (format!("<{p}:{local}{attrs}>"), format!("</{p}:{local}>")),
        _ => (format!("<{local} xmlns=\"{ns}\"{attrs}>"), format!("</{local}>")),
    }
}

/// Fügt als erstes Kind ein; die richtige Stelle findet danach `order`.
fn insert(e: &mut Edits, parent: XNode, content: String, note: String) {
    let src = parent.document().input_text();
    match parent.first_child() {
        Some(f) => e.add(f.range().start..f.range().start, content, note),
        None => {
            // <x/> öffnen
            let r = parent.range();
            let open = src[r.clone()].trim_end_matches('>').trim_end_matches('/').trim_end();
            e.add(r, format!("{open}>{content}</{}>", qname(&parent)), note);
        }
    }
}

fn child<'a>(n: XNode<'a>, path: &str) -> Option<XNode<'a>> {
    path.split('/').try_fold(n, |n, p| n.children().find(|c| c.is_element() && c.tag_name().name() == p))
}

/// Der Geschäftsprozess ist bei XRechnung und Peppol Pflicht und hat einen festgelegten Vorgabewert.
fn process(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let root = c.doc.root_element();
    let g = c.guideline.to_lowercase();
    if !(g.contains("xrechnung") || g.contains("peppol")) {
        return e;
    }
    let note = "Geschäftsprozess (BT-23) mit dem Vorgabewert ergänzt".to_string();
    match c.syntax {
        Syntax::UblInvoice | Syntax::UblCreditNote if child(root, "ProfileID").is_none() => {
            let (a, b) = tags(root, CBC, "ProfileID", "");
            insert(&mut e, root, format!("{a}{PROCESS}{b}"), note);
        }
        Syntax::Cii => {
            let Some(p) = child(root, "ExchangedDocumentContext") else { return e };
            let ram = p.children().find(|c| c.is_element()).and_then(|c| c.tag_name().namespace()).unwrap_or("");
            if child(p, "BusinessProcessSpecifiedDocumentContextParameter").is_none() && !ram.is_empty() {
                let (a, b) = tags(p, ram, "BusinessProcessSpecifiedDocumentContextParameter", "");
                let (x, y) = tags(p, ram, "ID", "");
                insert(&mut e, p, format!("{a}{x}{PROCESS}{y}{b}"), note);
            }
        }
        _ => {}
    }
    e
}

/// Vom Anwender vorgegebene Werte für fehlende Angaben
fn supplied(c: &Ctx) -> Edits {
    let mut e = Edits::default();
    let root = c.doc.root_element();
    let ubl = matches!(c.syntax, Syntax::UblInvoice | Syntax::UblCreditNote);
    for (field, value) in c.set {
        let agreement = "SupplyChainTradeTransaction/ApplicableHeaderTradeAgreement";
        let (ubl_party, cii_party) = match field.as_str() {
            "BT-34" => ("AccountingSupplierParty/Party", "SellerTradeParty"),
            "BT-49" => ("AccountingCustomerParty/Party", "BuyerTradeParty"),
            _ => ("", ""),
        };
        let parent = if ubl {
            if ubl_party.is_empty() { Some(root) } else { child(root, ubl_party) }
        } else {
            child(root, agreement).and_then(|a| if cii_party.is_empty() { Some(a) } else { child(a, cii_party) })
        };
        let Some(parent) = parent else { continue };
        let existing = match (field.as_str(), ubl) {
            ("BT-10", _) => "BuyerReference",
            (_, true) => "EndpointID",
            _ => "URIUniversalCommunication",
        };
        // Vorhandene Angaben des Ausstellers werden nicht ersetzt.
        if child(parent, existing).is_some_and(|x| x.descendants().any(|t| t.is_text() && !t.text().unwrap_or("").trim().is_empty())) {
            continue;
        }
        let ns = if ubl { CBC } else { parent.tag_name().namespace().unwrap_or("") };
        // Ein leeres Element an dieser Stelle ersetzen
        if let Some(x) = child(parent, existing) {
            e.edits.push((x.range(), String::new()));
        }
        let content = if existing == "BuyerReference" {
            let (a, b) = tags(parent, ns, existing, "");
            format!("{a}{}{b}", escape(value))
        } else {
            let (scheme, id) = match value.split_once(':') {
                _ if is_email(value) => ("EM", value.as_str()),
                Some((s, v)) => (s, v),
                None => ("EM", value.as_str()),
            };
            let attr = format!(" schemeID=\"{}\"", escape(scheme));
            if ubl {
                let (a, b) = tags(parent, ns, existing, &attr);
                format!("{a}{}{b}", escape(id))
            } else {
                let (a, b) = tags(parent, ns, existing, "");
                let (x, y) = tags(parent, ns, "URIID", &attr);
                format!("{a}{x}{}{y}{b}", escape(id))
            }
        };
        insert(&mut e, parent, content, format!("{field} nach Ihrer Vorgabe ergänzt: {value}"));
    }
    e
}

// ------------------------------------------------------------------------ PDF

/// Setzt das reparierte XML ein und ergänzt, was die Datei als ZUGFeRD/Factur-X ausweist.
fn pdf(bytes: &[u8], input: &Input, xml: &str, xml_changed: bool, before: Option<&Report>) -> Result<(Vec<u8>, Vec<String>)> {
    let info = input.pdf.as_ref().expect("nur für PDF");
    let mut doc = Pdf::load_mem(bytes)?;
    let mut notes = vec![];
    if doc.is_encrypted() {
        bail!("Verschlüsselte PDF-Dateien werden nicht verändert");
    }
    let named = |d: &Dictionary| {
        d.has(b"EF") && [&b"UF"[..], b"F"].iter().any(|k| {
            let s = d.get(k).and_then(|o| doc.dereference(o)).ok().and_then(|o| o.1.as_str().ok());
            s.is_some_and(|s| input::pdf_text(s) == info.xml_name)
        })
    };
    let specs: Vec<ObjectId> =
        doc.objects.iter().filter(|(_, o)| o.as_dict().is_ok_and(&named)).map(|(id, _)| *id).collect();
    let [spec] = specs[..] else {
        // Nur direkt abgelegte oder doppelte Dateiangaben landen hier.
        if xml_changed {
            bail!("Der Aufbau des PDF ist ungewöhnlich; bitte das XML herausholen und einzeln reparieren");
        }
        return Ok((bytes.to_vec(), notes));
    };
    let stream = {
        let d = doc.get_object(spec)?.as_dict()?;
        let (_, ef) = doc.dereference(d.get(b"EF")?)?;
        let ef = ef.as_dict()?;
        ef.get(b"UF").or_else(|_| ef.get(b"F"))?.as_reference()?
    };
    if xml_changed {
        let mut s = Stream::new(
            dictionary! {
                "Type" => "EmbeddedFile", "Subtype" => "text/xml",
                "Params" => dictionary! { "Size" => xml.len() as i64, "ModDate" => Object::string_literal(pdf_date()) },
            },
            xml.as_bytes().to_vec(),
        );
        let _ = s.compress();
        doc.objects.insert(stream, Object::Stream(s));
        let d = doc.get_object_mut(spec)?.as_dict_mut()?;
        d.set("EF", dictionary! { "F" => stream, "UF" => stream });
    }

    let parsed = Document::parse(xml)?;
    let syntax = input::detect(parsed.root_element())?;
    let guideline = model::read(parsed.root_element(), syntax).guideline.unwrap_or_default();
    let faulty = before.is_some_and(|r| r.findings.iter().any(|f| f.source == "PDF"));
    let level = level(&guideline);
    if faulty && syntax == Syntax::Cii && info.invoice_count == 1
        && let Some(level) = level
    {
        let name = if level == "XRECHNUNG" { "xrechnung.xml" } else { "factur-x.xml" };
        if info.xml_name != name {
            let d = doc.get_object_mut(spec)?.as_dict_mut()?;
            d.set("F", Object::string_literal(name));
            d.set("UF", Object::string_literal(name));
            if info.files.is_empty() {
                // Der Namensbaum muss sortiert sein; bei nur einer Datei ist er es immer.
                doc.objects.values_mut().for_each(|o| rename(o, &info.xml_name, name, 0));
            }
            notes.push(format!("Eingebettetes XML umbenannt: „{}“ → „{name}“", info.xml_name));
        }
        if !matches!(info.relationship.as_deref(), Some("Alternative" | "Data" | "Source")) {
            let rel = if matches!(level, "MINIMUM" | "BASIC WL") { "Data" } else { "Alternative" };
            doc.get_object_mut(spec)?.as_dict_mut()?.set("AFRelationship", rel);
            notes.push(format!("Beziehung zwischen XML und PDF angegeben ({rel})"));
        }
        if let Object::Stream(s) = doc.get_object_mut(stream)?
            && !s.dict.has(b"Subtype")
        {
            s.dict.set("Subtype", "text/xml");
        }
        associate(&mut doc, spec)?;
        if info.xmp_level.as_deref() != Some(level) || info.xmp_file.as_deref() != Some(name) {
            let old = info.xmp_level.is_some() || info.xmp_file.is_some();
            if metadata(&mut doc, level, name, old)? {
                notes.push(format!("ZUGFeRD/Factur-X-Angaben in die PDF-Metadaten geschrieben (Profil {level})"));
            }
        }
    }
    if !xml_changed && notes.is_empty() {
        return Ok((bytes.to_vec(), notes));
    }
    if xml_changed {
        notes.push("Berichtigtes XML in das PDF eingesetzt; die sichtbaren Seiten sind unverändert".into());
    }
    let mut out = vec![];
    doc.save_to(&mut out).context("PDF nicht schreibbar")?;
    Ok((out, notes))
}

fn level(guideline: &str) -> Option<&'static str> {
    let g = guideline.to_lowercase();
    Some(match g.as_str() {
        _ if g.contains("xrechnung") => "XRECHNUNG",
        "urn:cen.eu:en16931:2017" => "EN 16931",
        _ if !(g.contains("factur-x") || g.contains("zugferd")) => return None,
        _ if g.ends_with(":minimum") => "MINIMUM",
        _ if g.ends_with(":basicwl") => "BASIC WL",
        _ if g.ends_with(":basic") => "BASIC",
        _ if g.ends_with(":extended") => "EXTENDED",
        _ => return None,
    })
}

fn pdf_date() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // Tage seit 1970 in ein Datum umrechnen (Verfahren von Howard Hinnant)
    let z = (secs / 86400) as i64 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    let t = secs % 86400;
    format!("D:{y:04}{m:02}{d:02}{:02}{:02}{:02}Z", t / 3600, t / 60 % 60, t % 60)
}

fn rename(o: &mut Object, old: &str, new: &str, depth: usize) {
    match o {
        Object::Array(a) if depth < 20 => {
            for i in 0..a.len() {
                if a[i].as_str().is_ok_and(|s| input::pdf_text(s) == old) && matches!(a.get(i + 1), Some(Object::Reference(_))) {
                    a[i] = Object::string_literal(new);
                }
                rename(&mut a[i], old, new, depth + 1);
            }
        }
        Object::Dictionary(d) if depth < 20 => d.iter_mut().for_each(|(_, v)| rename(v, old, new, depth + 1)),
        _ => {}
    }
}

/// Trägt die Datei im AF-Verzeichnis des Dokuments ein.
fn associate(doc: &mut Pdf, spec: ObjectId) -> Result<()> {
    let af = doc.catalog()?.get(b"AF").ok().cloned();
    let mut list = match &af {
        Some(o) => doc.dereference(o)?.1.as_array().cloned().unwrap_or_default(),
        None => vec![],
    };
    if !list.iter().any(|o| o.as_reference().is_ok_and(|r| r == spec)) {
        list.push(Object::Reference(spec));
        doc.catalog_mut()?.set("AF", list);
    }
    Ok(())
}

const FX: &str = "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#";

/// Schreibt Profil und Dateiname in die XMP-Metadaten; `false`, wenn deren Aufbau das nicht zulässt.
fn metadata(doc: &mut Pdf, level: &str, file: &str, replace: bool) -> Result<bool> {
    let id = doc.catalog()?.get(b"Metadata").and_then(|o| o.as_reference()).ok();
    let old = match id.and_then(|id| doc.get_object(id).ok()) {
        Some(Object::Stream(s)) => {
            String::from_utf8(s.decompressed_content().unwrap_or_else(|_| s.content.clone())).unwrap_or_default()
        }
        _ => String::new(),
    };
    let text = if replace {
        // Vorhandene Angaben ersetzen, als Element oder als Attribut geschrieben
        let swap = |t: String, field: &str, value: &str| {
            let el = Regex::new(&format!(r"(<(\w+):{field}>)[^<]*(</\w+:{field}>)")).expect("fester Ausdruck");
            let at = Regex::new(&format!(r#"(\w+:{field}=)("[^"]*"|'[^']*')"#)).expect("fester Ausdruck");
            let t = el.replace_all(&t, format!("${{1}}{value}${{3}}")).into_owned();
            at.replace_all(&t, format!("${{1}}\"{value}\"")).into_owned()
        };
        swap(swap(old, "ConformanceLevel", level), "DocumentFileName", file)
    } else {
        let base = if old.contains("</rdf:RDF>") {
            old
        } else if old.is_empty() {
            "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"></rdf:RDF></x:xmpmeta>\n\
             <?xpacket end=\"w\"?>"
                .to_string()
        } else {
            return Ok(false);
        };
        let property = |n: &str, d: &str| {
            format!(
                "<rdf:li rdf:parseType=\"Resource\"><pdfaProperty:name>{n}</pdfaProperty:name>\
                 <pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category>\
                 <pdfaProperty:description>{d}</pdfaProperty:description></rdf:li>"
            )
        };
        let ns = "xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" \
                  xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" \
                  xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\"";
        // PDF/A verlangt, dass eigene Metadatenfelder beschrieben sind.
        let schema = format!(
            "<rdf:li rdf:parseType=\"Resource\" {ns}><pdfaSchema:schema>Factur-X PDFA Extension Schema</pdfaSchema:schema>\
             <pdfaSchema:namespaceURI>{FX}</pdfaSchema:namespaceURI><pdfaSchema:prefix>fx</pdfaSchema:prefix>\
             <pdfaSchema:property><rdf:Seq>{}{}{}{}</rdf:Seq></pdfaSchema:property></rdf:li>",
            property("DocumentFileName", "name of the embedded XML invoice file"),
            property("DocumentType", "INVOICE"),
            property("Version", "The actual version of the Factur-X XML schema"),
            property("ConformanceLevel", "The conformance level of the embedded Factur-X data"),
        );
        let fx = format!(
            "<rdf:Description rdf:about=\"\" xmlns:fx=\"{FX}\"><fx:DocumentType>INVOICE</fx:DocumentType>\
             <fx:DocumentFileName>{file}</fx:DocumentFileName><fx:Version>1.0</fx:Version>\
             <fx:ConformanceLevel>{level}</fx:ConformanceLevel></rdf:Description>"
        );
        let bag = base.find("<pdfaExtension:schemas").and_then(|i| Some(i + base[i..].find("</rdf:Bag>")?));
        let (t, extra) = match bag {
            // Es gibt nur eine Liste solcher Beschreibungen, also dort anfügen.
            Some(i) => (format!("{}{schema}{}", &base[..i], &base[i..]), String::new()),
            None => {
                let d = format!(
                    "<rdf:Description rdf:about=\"\" {ns}><pdfaExtension:schemas><rdf:Bag>{schema}</rdf:Bag>\
                     </pdfaExtension:schemas></rdf:Description>"
                );
                (base, d)
            }
        };
        let i = t.rfind("</rdf:RDF>").expect("oben geprüft");
        format!("{}{extra}{fx}{}", &t[..i], &t[i..])
    };
    if Document::parse(text.trim_matches(['\0', ' ', '\n', '\r', '\u{FEFF}'])).is_err() {
        return Ok(false);
    }
    // PDF/A verlangt unkomprimierte Metadaten.
    let s = Stream::new(dictionary! { "Type" => "Metadata", "Subtype" => "XML" }, text.into_bytes()).with_compression(false);
    match id {
        Some(id) => {
            doc.objects.insert(id, Object::Stream(s));
        }
        None => {
            let id = doc.add_object(s);
            doc.catalog_mut()?.set("Metadata", id);
        }
    }
    Ok(true)
}
