//! Prüft den Regel-Interpreter gegen die Testsuiten der Regelwerk-Herausgeber.
//!
//! - `cen`, `peppol`: VEFA-Testsets; je Fall steht dabei, welche Regel anschlagen muss oder nicht darf.
//! - `kosit`: Instanzen mit xmute-Anweisungen, die gezielt Fehler einbauen.
//! - `valid`: vollständige Rechnungen der XRechnung-Testsuite, die fehlerfrei sein müssen.

use erechnung::check::{self, Severity, load_schematron};
use erechnung::schematron::Schema;
use erechnung::{input, model};
use regex::Regex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

fn files(dir: &str) -> Vec<PathBuf> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "xml" || x == "pdf") {
                out.push(p);
            }
        }
    }
    let mut v = vec![];
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(dir), &mut v);
    v.sort();
    assert!(!v.is_empty());
    v
}

type Schemas = HashMap<String, Schema>;

/// Verteilt Dateien auf Threads; jeder lädt die Regelwerke für sich.
fn parallel(files: Vec<PathBuf>, f: impl Fn(&Path, &mut Schemas, &mut Vec<String>) -> usize + Sync) {
    let next = AtomicUsize::new(0);
    let errors = Mutex::new(vec![]);
    let cases = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    std::thread::scope(|s| {
        for _ in 0..threads {
            let work = || {
                let mut schemas = HashMap::new();
                let mut errs = vec![];
                while let Some(p) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    cases.fetch_add(f(p, &mut schemas, &mut errs), Ordering::Relaxed);
                }
                errors.lock().unwrap().extend(errs);
            };
            std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).unwrap();
        }
    });
    let mut e = errors.into_inner().unwrap();
    e.sort();
    println!("{} Fälle", cases.load(Ordering::Relaxed));
    assert!(e.is_empty(), "{} Abweichungen:\n{}", e.len(), e.join("\n"));
}

fn schema<'s>(schemas: &'s mut Schemas, name: &str) -> &'s Schema {
    schemas.entry(name.to_string()).or_insert_with(|| load_schematron(name).unwrap())
}

/// Vergleicht: schlägt `id` in `xml` an?
fn expect(s: &Schema, xml: &str, id: &str, fails: bool) -> Result<(), String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("XML: {e}"))?;
    let hits: Vec<_> = s.validate(doc.root()).into_iter().filter(|f| f.id == id).collect();
    if hits.is_empty() != fails {
        return Ok(());
    }
    let detail = hits.first().map_or(String::new(), |h| format!(" bei {:?} {:?}", h.location, h.error));
    Err(format!("{id}: erwartet {}{detail}", if fails { "Fehler" } else { "kein Fehler" }))
}

fn vefa(dir: &str, prefix: &str) {
    parallel(files(dir), |p, schemas, errs| {
        let src = std::fs::read_to_string(p).unwrap();
        let doc = roxmltree::Document::parse(&src).unwrap();
        let mut n = 0;
        for (k, t) in doc.descendants().filter(|n| n.tag_name().name() == "test").enumerate() {
            let Some(inv) = t.children().rfind(|c| c.is_element()) else { continue };
            let syntax = match inv.tag_name().name() {
                "CrossIndustryInvoice" => "CII",
                "Invoice" | "CreditNote" => "UBL",
                _ => continue,
            };
            let s = schema(schemas, &format!("{prefix}-{syntax}"));
            for a in t.children().filter(|c| c.tag_name().name() == "assert").flat_map(|a| a.children()) {
                let fails = match a.tag_name().name() {
                    "success" => false,
                    "error" | "warning" | "fatal" => true,
                    _ => continue,
                };
                n += 1;
                if let Err(e) = expect(s, &src[inv.range()], a.text().unwrap_or("").trim(), fails) {
                    errs.push(format!("{} #{}: {e}", p.file_name().unwrap().display(), k + 1));
                }
            }
        }
        n
    });
}

#[test]
fn cen_unit_tests() {
    vefa("cen", "EN16931");
}

#[test]
fn peppol_unit_tests() {
    vefa("peppol", "PEPPOL");
}

/// Wendet eine xmute-Anweisung an und liefert die veränderten Dokumente.
fn mutate(src: &str, pi: &HashMap<String, String>, target: roxmltree::Node) -> Vec<String> {
    let r = target.range();
    let put = |range: std::ops::Range<usize>, new: &str| format!("{}{new}{}", &src[..range.start], &src[range.end..]);
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let inner = || {
        let (a, b) = (target.first_child()?.range().start, target.last_child()?.range().end);
        Some(a..b)
    };
    match pi["mutator"].as_str() {
        "identity" => vec![src.to_string()],
        "remove" => match pi.get("attribute") {
            Some(a) => target.attribute_node(a.as_str()).map(|a| put(a.range(), "")).into_iter().collect(),
            None => vec![put(r, "")],
        },
        "empty" if pi.contains_key("attribute") => {
            target.attribute_node(pi["attribute"].as_str()).map(|a| put(a.range_value(), "")).into_iter().collect()
        }
        "empty" => inner().map(|i| put(i, "")).into_iter().collect(),
        "code" => {
            let Some(values) = pi.get("values") else { return vec![] };
            let sep = pi.get("separator").map_or(",", |s| s);
            values
                .split(sep)
                .filter_map(|v| match pi.get("attribute") {
                    Some(a) => Some(put(target.attribute_node(a.as_str())?.range_value(), &esc(v.trim()))),
                    None => Some(put(inner()?, &esc(v.trim()))),
                })
                .collect()
        }
        _ => vec![],
    }
}

#[test]
fn kosit_mutation_tests() {
    let attrs = Regex::new(r#"([\w-]+)="([^"]*)""#).unwrap();
    parallel(files("kosit"), |p, schemas, errs| {
        let src = std::fs::read_to_string(p).unwrap();
        let doc = roxmltree::Document::parse(&src).unwrap();
        let mut n = 0;
        for d in doc.descendants() {
            let Some(pi) = d.pi().filter(|p| p.target == "xmute") else { continue };
            let pi: HashMap<String, String> =
                attrs.captures_iter(pi.value.unwrap_or("")).map(|c| (c[1].into(), c[2].into())).collect();
            let Some(target) = d.next_sibling_element() else { continue };
            for m in mutate(&src, &pi, target) {
                for (key, fails) in [("schematron-invalid", true), ("schematron-valid", false)] {
                    let ids = pi.get(key).map_or("", |s| s);
                    for id in ids.split([' ', ',']).filter(|s| !s.is_empty()) {
                        let (kind, id) = id.split_once(':').unwrap();
                        let name = if kind == "xrcii" { "XRechnung-CII" } else { "XRechnung-UBL" };
                        n += 1;
                        if let Err(e) = expect(schema(schemas, name), &m, id, fails) {
                            let what = pi.get("description").or(pi.get("values")).map_or("", |s| s);
                            let file = p.file_name().unwrap().display();
                            errs.push(format!("{file} {} „{what}“: {e}", pi["mutator"]));
                        }
                    }
                }
            }
        }
        n
    });
}

#[test]
fn valid_invoices() {
    parallel(files("valid"), |p, _, errs| {
        let i = input::load(p).unwrap();
        let doc = roxmltree::Document::parse(&i.xml).unwrap();
        let root = doc.root_element();
        let syntax = input::detect(root).unwrap();
        let inv = model::read(root, syntax);
        let r = check::check(&i, root, syntax, &inv, None).unwrap();
        for f in r.findings.iter().filter(|f| f.severity == Severity::Error) {
            errs.push(format!("{}: {} {} {:?}", p.file_name().unwrap().display(), f.id, f.text, f.locations.first()));
        }
        for (what, ok) in [
            ("Nummer", inv.number.is_some()),
            ("Datum", inv.issue_date.is_some()),
            ("Verkäufer", inv.seller.name.is_some()),
            ("Käufer", inv.buyer.name.is_some()),
            ("Positionen", inv.lines.iter().all(|l| l.net.is_some() && l.name.is_some())),
            ("Steuern", !inv.taxes.is_empty()),
            ("Zahlbetrag", inv.totals.due.is_some()),
        ] {
            if !ok {
                errs.push(format!("{}: {what} nicht gelesen", p.file_name().unwrap().display()));
            }
        }
        1
    });
}
