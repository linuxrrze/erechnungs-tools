//! Wählt die passenden Regelwerke und führt alle Prüfungen aus.

use crate::input::{Input, PdfInfo, Syntax};
use crate::model::Invoice;
use crate::signature::{self, Integrity, Signature};
use crate::xpath::{XNode, parse_decimal};
use crate::{schematron, xsd};
use anyhow::{Result, anyhow};
use bigdecimal::BigDecimal;
use include_dir::{Dir, include_dir};
use serde::Serialize;
use std::collections::HashMap;

static RULES: Dir = include_dir!("$CARGO_MANIFEST_DIR/rules");

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Serialize)]
pub struct Finding {
    pub severity: Severity,
    /// Herkunft: XSD, Regelwerk oder eigene Prüfung
    pub source: String,
    pub id: String,
    pub text: String,
    pub count: usize,
    /// Fundstellen im XML (die ersten)
    pub locations: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Error,
    Warning,
    Info,
    /// Vorhanden, wird von diesem Programm aber nicht geprüft
    Unchecked,
    Passed,
    /// Betrifft nichts, was in dieser Rechnung vorkommt
    NotApplicable,
}

impl From<Severity> for Status {
    fn from(s: Severity) -> Status {
        match s {
            Severity::Error => Status::Error,
            Severity::Warning => Status::Warning,
            Severity::Info => Status::Info,
        }
    }
}

/// Eine einzelne Prüfung mit ihrem Ergebnis
#[derive(Serialize)]
pub struct Check {
    pub source: String,
    pub id: String,
    pub text: String,
    pub status: Status,
}

#[derive(Serialize)]
pub struct Report {
    pub valid: bool,
    pub syntax: &'static str,
    pub profile: String,
    /// Durchgeführte Prüfungen
    pub performed: Vec<String>,
    pub findings: Vec<Finding>,
    /// Alle Prüfungen, auch die bestandenen
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
}

impl Report {
    pub fn count(&self, s: Severity) -> usize {
        self.findings.iter().filter(|f| f.severity == s).count()
    }
}

pub fn versions() -> &'static str {
    file("VERSIONS.txt").unwrap_or("")
}

fn file(path: &str) -> Option<&'static str> {
    RULES.get_file(path)?.contents_utf8()
}

struct Plan {
    profile: String,
    xsd: &'static str,
    /// Bezeichnung und Datei
    sch: Vec<(&'static str, &'static str)>,
}

fn plan(syntax: Syntax, guideline: &str) -> Plan {
    let g = guideline.to_lowercase();
    if syntax == Syntax::Zugferd1 {
        let level = g.rsplit(':').next().unwrap_or("").to_uppercase();
        return Plan {
            profile: format!("ZUGFeRD 1.0 {level}").trim().into(),
            xsd: "zf1",
            sch: vec![("ZUGFeRD 1.0", "ZUGFeRD-1.0")],
        };
    }
    let cii = syntax == Syntax::Cii;
    let en = if cii { ("EN 16931 (CEN, CII)", "EN16931-CII") } else { ("EN 16931 (CEN, UBL)", "EN16931-UBL") };
    let xsd = if cii { "cii" } else { "ubl" };
    if g.contains("kosit") && g.contains("xrechnung") {
        // Die Version steht im ersten XRechnung-Teil der Kennung.
        let version = g
            .split("xrechnung_")
            .nth(1)
            .map(|v| v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>())
            .unwrap_or_default();
        let kind = if g.contains("cvd") {
            " CVD"
        } else if g.contains("extension") {
            " Extension"
        } else {
            ""
        };
        return Plan {
            profile: format!("XRechnung {version}{kind}"),
            xsd,
            sch: vec![en, ("XRechnung (KoSIT)", if cii { "XRechnung-CII" } else { "XRechnung-UBL" })],
        };
    }
    if g.contains("peppol.eu:2017:poacc:billing") {
        return Plan {
            profile: "Peppol BIS Billing 3.0".into(),
            xsd,
            sch: vec![en, ("Peppol BIS Billing", if cii { "PEPPOL-CII" } else { "PEPPOL-UBL" })],
        };
    }
    if cii && (g.contains("factur-x") || g.contains("zugferd")) {
        for (tail, name, xsd, sch) in [
            (":minimum", "MINIMUM", "fx-minimum", "FACTURX-minimum"),
            (":basicwl", "BASIC WL", "fx-basicwl", "FACTURX-basicwl"),
            (":basic", "BASIC", "fx-basic", "FACTURX-basic"),
            (":extended", "EXTENDED", "fx-extended", "FACTURX-extended"),
        ] {
            if g.ends_with(tail) {
                return Plan { profile: format!("ZUGFeRD/Factur-X {name}"), xsd, sch: vec![("Factur-X", sch)] };
            }
        }
    }
    let profile = match g.as_str() {
        "urn:cen.eu:en16931:2017" => "EN 16931".into(),
        "" => "ohne Profilkennung".into(),
        _ => format!("unbekannt ({guideline})"),
    };
    Plan { profile, xsd, sch: vec![en] }
}

/// Abweichende Schweregrade, die KoSIT je Szenario in scenarios.xml festlegt
fn custom_levels(root: XNode, guideline: &str) -> HashMap<String, Severity> {
    let mut m = HashMap::new();
    let Some(doc) = file("scenarios.xml").and_then(|s| roxmltree::Document::parse(s).ok()) else { return m };
    let scenario = doc.descendants().filter(|n| n.tag_name().name() == "scenario").find(|s| {
        s.children().find(|c| c.tag_name().name() == "match").and_then(|c| c.text()).is_some_and(|t| {
            t.contains(&format!("'{guideline}'")) && t.contains(&format!(":{}", root.tag_name().name()))
        })
    });
    for l in scenario.into_iter().flat_map(|s| s.descendants()).filter(|n| n.tag_name().name() == "customLevel") {
        let level = severity(l.attribute("level"), false);
        m.extend(l.text().unwrap_or("").split_whitespace().map(|id| (id.to_string(), level)));
    }
    m
}

fn severity(flag: Option<&str>, report: bool) -> Severity {
    match flag {
        Some("warning") => Severity::Warning,
        Some("information" | "info") => Severity::Info,
        None if report => Severity::Warning,
        _ => Severity::Error,
    }
}

#[derive(Default)]
struct Collector {
    findings: Vec<Finding>,
    index: HashMap<(Severity, String, String, String), usize>,
}

impl Collector {
    /// Gleiche Meldungen an mehreren Stellen werden zusammengefasst.
    fn add(&mut self, severity: Severity, source: &str, id: &str, text: String, location: Option<String>) {
        let key = (severity, source.to_string(), id.to_string(), text.clone());
        if let Some(i) = self.index.get(&key) {
            let f = &mut self.findings[*i];
            f.count += 1;
            f.locations.extend(location);
            return;
        }
        self.index.insert(key, self.findings.len());
        self.findings.push(Finding {
            severity,
            source: source.into(),
            id: id.into(),
            text,
            count: 1,
            locations: location.into_iter().collect(),
        });
    }
}

/// Viele Texte beginnen mit der Kennung in Klammern; Factur-X führt sie nur dort.
fn split_id(id: &str, text: &str) -> (String, String) {
    match text.strip_prefix('[').and_then(|t| t.split_once(']')) {
        Some((id, t)) if !id.contains(' ') => (id.to_string(), t.trim_start_matches([' ', '-', ':']).to_string()),
        _ if id.is_empty() => ("Regel".to_string(), text.to_string()),
        _ => (id.to_string(), text.to_string()),
    }
}

/// Listet die eigenen Prüfungen; ihr Status ergibt sich aus den Meldungen.
fn own_checks(input: &Input, syntax: Syntax, signed: bool, findings: &[Finding]) -> Vec<Check> {
    let status = |source: &str, id: &str| {
        findings.iter().filter(|f| f.source == source && f.id == id).map(|f| f.severity).min().map(Status::from)
    };
    let mut v = vec![];
    let mut add = |source: &str, id: &str, text: &str, status: Status| {
        v.push(Check { source: source.into(), id: id.into(), text: text.into(), status });
    };
    let passed = |source: &str, id: &str| status(source, id).unwrap_or(Status::Passed);

    // Ohne diese beiden käme es nicht zur Prüfung.
    add("XML", "Aufbau", "XML ist wohlgeformt und enthält keine DTD", Status::Passed);
    add("XML", "Format", &format!("Rechnungsformat erkannt: {}", syntax.label()), Status::Passed);
    add("XML", "Kodierung", "Zeichenkodierung ist bekannt und passt zum Inhalt", passed("XML", "Kodierung"));
    let t = "Profil der Rechnung ist bekannt, aktuell und als E-Rechnung zugelassen";
    add("XML", "Profil", t, passed("Hinweis", "Profil"));
    if signed {
        let t = "Inhalt ist seit dem Signieren unverändert, und die Signatur passt zum Zertifikat";
        // Eine Meldung ohne Beanstandung ist ein Hinweis; nicht prüfbare Signaturen sind eine Warnung.
        let intact = match status("Signatur", "Unversehrtheit") {
            Some(Status::Error) => Status::Error,
            Some(Status::Warning) => Status::Unchecked,
            _ => Status::Passed,
        };
        add("Signatur", "Unversehrtheit", t, intact);
        let known = |id| if intact == Status::Passed { passed("Signatur", id) } else { Status::NotApplicable };
        add("Signatur", "Umfang", "Signatur schützt die ganze Datei", known("Umfang"));
        let t = "Zertifikat war beim Signieren gültig, ist nicht selbst ausgestellt und nutzt sichere Verfahren";
        add("Signatur", "Zertifikat", t, known("Zertifikat"));
        let t = "Aussteller ist vertrauenswürdig (EU-Vertrauensliste) und Zertifikat nicht gesperrt";
        add("Signatur", "Vertrauen", t, Status::Unchecked);
    } else {
        add("Signatur", "Signatur", "Keine elektronische Signatur gefunden", Status::NotApplicable);
    }
    if input.pdf.is_some() {
        let foreign = status("PDF", "Hülle").is_some();
        add("PDF", "Einbettung", "PDF enthält genau ein Rechnungs-XML", passed("PDF", "Einbettung"));
        add("PDF", "Hülle", "PDF ist als ZUGFeRD/Factur-X-Datei erkennbar", passed("PDF", "Hülle"));
        for (id, t) in [
            ("Syntax", "Eingebettetes XML hat das Format UN/CEFACT CII"),
            ("Dateiname", "Eingebettetes XML trägt den vorgeschriebenen Namen"),
            ("PDF/A", "PDF weist sich als PDF/A-3 aus (nur die Angabe, nicht die volle Konformität)"),
            ("XMP", "Profil und Dateiname in den PDF-Metadaten passen zum XML"),
            ("AFRelationship", "Beziehung des XML zum PDF ist angegeben"),
        ] {
            add("PDF", id, t, if foreign { Status::NotApplicable } else { passed("PDF", id) });
        }
    }
    let t = "Elemente, Reihenfolge, Anzahl und Datentypen entsprechen dem Schema";
    add("XML-Schema", "XSD", t, passed("XML-Schema", "XSD"));
    if syntax == Syntax::Zugferd1 {
        add("Rechenprobe", "Summe", "Summen sind rechnerisch richtig", passed("Rechenprobe", "Summe"));
    }
    v
}

pub fn load_schematron(name: &str) -> Result<schematron::Schema> {
    let src = file(&format!("sch/{name}.sch")).ok_or_else(|| anyhow!("Regelwerk {name} fehlt"))?;
    let include = |href: &str| file(&format!("sch/{}", href.rsplit('/').next()?));
    schematron::Schema::parse(src, &include).map_err(|e| anyhow!("Regelwerk {name}: {e}"))
}

pub fn load_xsd(name: &str) -> Result<xsd::Schema> {
    let dir = RULES.get_dir(format!("xsd/{name}")).ok_or_else(|| anyhow!("Schema {name} fehlt"))?;
    xsd::Schema::load(dir.files().filter_map(|f| f.contents_utf8())).map_err(|e| anyhow!("Schema {name}: {e}"))
}

pub fn parse(i: &Input) -> Result<roxmltree::Document<'_>> {
    roxmltree::Document::parse(&i.xml).map_err(|e| match e {
        roxmltree::Error::DtdDetected => anyhow!("XML enthält eine DTD; das ist in E-Rechnungen nicht zulässig"),
        e => anyhow!("XML ist nicht wohlgeformt: {e}"),
    })
}

pub struct Checked {
    pub invoice: Invoice,
    pub report: Report,
}

/// Liest und prüft eine Rechnung.
pub fn examine(i: &Input, detached: Option<Signature>) -> Result<Checked> {
    let doc = parse(i)?;
    let root = doc.root_element();
    let syntax = crate::input::detect(root)?;
    let invoice = crate::model::read(root, syntax);
    let report = check(i, root, syntax, &invoice, detached)?;
    Ok(Checked { invoice, report })
}

/// XML-Schema, gegen das eine Rechnung geprüft wird
pub fn schema_for(syntax: Syntax, guideline: &str) -> Result<xsd::Schema> {
    load_xsd(plan(syntax, guideline).xsd)
}

fn signature_findings(s: &Signature, c: &mut Collector) {
    let mut add = |sev, id: &str, t: String| c.add(sev, "Signatur", id, t, None);
    let day = |t: &str| match t.get(..10).map(|d| d.split('-').collect::<Vec<_>>()).as_deref() {
        Some([y, m, d]) => format!("{d}.{m}.{y}"),
        _ => t.to_string(),
    };
    let by = s.signer.as_ref().map_or("unbekannt".into(), |x| x.name.clone());
    match &s.integrity {
        Integrity::Broken(why) => {
            return add(Severity::Error, "Unversehrtheit", format!("Signatur ungültig: {why}. Angeblicher Unterzeichner: {by}."));
        }
        Integrity::Unknown(why) => {
            return add(Severity::Warning, "Unversehrtheit", format!("Signatur vorhanden, aber nicht prüfbar: {why}."));
        }
        Integrity::Intact => {}
    }
    let at = s.time.as_ref().map_or(String::new(), |t| format!(" am {} (eigene Angabe)", day(t)));
    let mut t = match &s.signer {
        Some(x) => {
            let q = if x.qualified { ", bezeichnet sich als qualifiziert" } else { "" };
            format!("Inhalt unverändert, signiert{at} von: {by}. Zertifikat ausgestellt von: {}{q}.", x.issuer)
        }
        None => format!("Inhalt unverändert, signiert{at}; ein Zertifikat mit dem Namen des Unterzeichners fehlt."),
    };
    t += " Ob dem Aussteller zu trauen ist, wurde nicht geprüft.";
    add(Severity::Info, "Unversehrtheit", t);
    if let Some(p) = &s.partial {
        add(Severity::Warning, "Umfang", format!("{p}."));
    }
    if s.extended {
        let t = "Nach dem Signieren wurde die Datei ergänzt, zum Beispiel um eine weitere Signatur. \
                 Die Rechnungsdaten sind unverändert, das sichtbare PDF kann abweichen.";
        add(Severity::Warning, "Umfang", t.into());
    }
    if s.sha1 {
        add(Severity::Warning, "Zertifikat", "Die Signatur nutzt das veraltete, unsichere Verfahren SHA-1.".into());
    }
    match &s.signer {
        None => add(Severity::Warning, "Zertifikat", "Ohne Zertifikat ist nicht erkennbar, wer signiert hat.".into()),
        Some(x) => {
            if x.self_signed {
                let t = "Das Zertifikat ist selbst ausgestellt und belegt nicht, wer signiert hat.";
                add(Severity::Warning, "Zertifikat", t.into());
            }
            let when = s.time.as_deref().and_then(|t| t.get(..10));
            let (from, to) = (x.not_before.get(..10).unwrap_or(""), x.not_after.get(..10).unwrap_or(""));
            if when.is_some_and(|w| w < from || w > to) {
                let t = format!("Zum angegebenen Zeitpunkt war das Zertifikat nicht gültig (gültig {} bis {}).", day(from), day(to));
                add(Severity::Warning, "Zertifikat", t);
            }
        }
    }
}

/// `detached`: Ergebnis einer Signatur, die in einer eigenen Datei liegt
pub fn check(
    input: &Input,
    root: XNode,
    syntax: Syntax,
    inv: &Invoice,
    detached: Option<Signature>,
) -> Result<Report> {
    let guideline = inv.guideline.as_deref().unwrap_or("");
    let plan = plan(syntax, guideline);
    let mut c = Collector::default();
    let mut performed = vec![];

    if input.encoding_errors {
        let t = "Die angegebene Zeichenkodierung ist unbekannt oder passt nicht zum Inhalt der Datei.";
        c.add(Severity::Error, "XML", "Kodierung", t.into(), None);
    }
    if let Some(p) = &input.pdf {
        pdf_checks(p, &plan, syntax, inv, &mut c);
        performed.push("PDF-Einbettung und Metadaten".into());
    }

    for v in load_xsd(plan.xsd)?.validate(root) {
        c.add(Severity::Error, "XML-Schema", "XSD", v.text, Some(v.location));
    }
    performed.push(format!("XML-Schema {}", syntax.label()));

    let mut signatures = signature::xml(root.document());
    if let Some(p) = &input.pdf {
        let same = |earlier: &[u8]| crate::input::parse(earlier).is_ok_and(|i| i.xml == input.xml);
        signatures.extend(p.signatures.iter().map(|s| signature::pdf(&input.raw, s, &same)));
    }
    signatures.extend(detached);
    signatures.iter().for_each(|s| signature_findings(s, &mut c));
    if !signatures.is_empty() {
        performed.push("Elektronische Signatur".into());
    }

    let mut rules = vec![];
    let levels = custom_levels(root, guideline);
    for (label, name) in &plan.sch {
        let schema = load_schematron(name)?;
        let level = |id: &str, flag: &Option<String>, report| {
            levels.get(id).copied().unwrap_or_else(|| severity(flag.as_deref(), report))
        };
        let (failures, outcomes) = schema.validate_timed(root.document().root(), &mut |_, _| {});
        rules.extend(outcomes.into_iter().map(|o| {
            let (id, text) = split_id(&o.id, &o.text);
            let status = match (o.tested, o.failed) {
                (0, _) => Status::NotApplicable,
                (_, 0) => Status::Passed,
                _ => level(&o.id, &o.flag, o.report).into(),
            };
            Check { source: label.to_string(), id, text, status }
        }));
        for f in failures {
            let sev = level(&f.id, &f.flag, f.report);
            let (id, text) = split_id(&f.id, &f.text);
            let text = match f.error {
                Some(e) => format!("{text} (Regel nicht auswertbar: {e})"),
                None => text,
            };
            c.add(sev, label, &id, text, f.location);
        }
        performed.push(format!("{label}: {} Regeln", schema.check_count()));
    }

    if syntax == Syntax::Zugferd1 {
        arithmetic(inv, &mut c);
        performed.push("Rechenprobe".into());
        let t = "ZUGFeRD 1.0 ist überholt und entspricht nicht der EN 16931. \
                 In Deutschland gilt es umsatzsteuerlich nicht als E-Rechnung.";
        c.add(Severity::Warning, "Hinweis", "Profil", t.into(), None);
    }
    if plan.profile.ends_with("MINIMUM") || plan.profile.ends_with("BASIC WL") {
        let t = "Dieses Profil enthält keine Rechnungspositionen und entspricht nicht der EN 16931. \
                 In Deutschland gilt es umsatzsteuerlich nicht als E-Rechnung.";
        c.add(Severity::Warning, "Hinweis", "Profil", t.into(), None);
    }
    if plan.profile.starts_with("unbekannt") || plan.profile.starts_with("ohne") {
        let t = "Profil nicht erkannt; geprüft wurde nur gegen die Kernnorm EN 16931.";
        c.add(Severity::Warning, "Hinweis", "Profil", t.into(), None);
    }
    if plan.profile.starts_with("XRechnung") && !plan.profile.contains(" 3.0") {
        let t = "Ältere XRechnung-Version; geprüft wurde gegen die Regeln der Version 3.0.";
        c.add(Severity::Warning, "Hinweis", "Profil", t.into(), None);
    }

    let mut findings = c.findings;
    findings.sort_by_key(|f| f.severity);
    let mut checks = own_checks(input, syntax, !signatures.is_empty(), &findings);
    checks.extend(rules);
    Ok(Report {
        valid: findings.iter().all(|f| f.severity != Severity::Error),
        syntax: syntax.label(),
        profile: plan.profile,
        performed,
        findings,
        checks,
    })
}

/// Dateinamen, an denen eine ZUGFeRD/Factur-X-Datei erkennbar ist
const STANDARD_NAMES: [&str; 3] = ["factur-x.xml", "xrechnung.xml", "zugferd-invoice.xml"];

/// Prüft die PDF-Hülle nach den Regeln BR-HYBRID der Factur-X/ZUGFeRD-Spezifikation (Anhang 3.d).
///
/// Bei Rechnungen innerhalb Deutschlands ist das XML die Rechnung; ist es gültig und auslesbar, liegt eine
/// gültige E-Rechnung vor (BR-FX-DE-03, BMF-Schreiben vom 15.10.2024 Rn. 31). Mängel der Hülle sind dann
/// nur Warnungen.
fn pdf_checks(p: &PdfInfo, plan: &Plan, syntax: Syntax, inv: &Invoice, c: &mut Collector) {
    let mut add = |s, id: &str, t: String| c.add(s, "PDF", id, t, None);
    if p.invoice_count > 1 {
        let t = format!("Das PDF enthält {} Rechnungs-XML; geprüft wurde {}.", p.invoice_count, p.xml_name);
        add(Severity::Error, "Einbettung", t);
    }
    let named = STANDARD_NAMES.iter().any(|n| n.eq_ignore_ascii_case(&p.xml_name));
    if p.xmp_level.is_none() && !named {
        let t = format!(
            "Das PDF ist keine ZUGFeRD/Factur-X-Datei: Das XML heißt „{}“, und die Metadaten nennen kein Profil. \
             Maßgeblich ist das eingebettete XML; manche Programme finden es unter diesem Namen aber nicht.",
            p.xml_name
        );
        add(Severity::Warning, "Hülle", t);
        return;
    }
    let german = |x: &Option<String>| x.as_deref() == Some("DE");
    let domestic = german(&inv.seller.country) && german(&inv.buyer.country);
    let must = if domestic { Severity::Warning } else { Severity::Error };

    if matches!(syntax, Syntax::UblInvoice | Syntax::UblCreditNote) {
        let t = "Das eingebettete XML ist UBL; ZUGFeRD und Factur-X verlangen UN/CEFACT CII.";
        add(must, "Syntax", t.into());
    }
    let want: &[&str] = match syntax {
        Syntax::Zugferd1 => &["ZUGFeRD-invoice.xml"],
        _ if plan.profile.starts_with("XRechnung") => &["xrechnung.xml", "factur-x.xml"],
        // ZUGFeRD 2.0 verwendete noch den alten Namen.
        _ => &["factur-x.xml", "zugferd-invoice.xml"],
    };
    if !want.contains(&p.xml_name.as_str()) {
        let t = format!("Das eingebettete XML heißt „{}“; ZUGFeRD/Factur-X verlangt „{}“.", p.xml_name, want[0]);
        add(must, "Dateiname", t);
    }
    match p.pdfa_part.as_deref() {
        // PDF/A-4f ist wahlweise zulässig (BR-HYBRID-02).
        Some("3" | "4") => {}
        Some(x) => add(must, "PDF/A", format!("Das PDF weist sich als PDF/A-{x} aus, verlangt ist PDF/A-3.")),
        None => add(must, "PDF/A", "Das PDF weist sich nicht als PDF/A-3 aus.".into()),
    }
    match &p.xmp_level {
        None => add(must, "XMP", "In den PDF-Metadaten fehlt die Angabe des ZUGFeRD/Factur-X-Profils.".into()),
        Some(l) => {
            let norm = |s: &str| s.to_uppercase().replace([' ', '-', '_'], "");
            let actual = match plan.profile.as_str() {
                "EN 16931" => "EN16931".to_string(),
                x if x.starts_with("XRechnung") => "XRECHNUNG".into(),
                x if x.contains("Factur-X") || x.starts_with("ZUGFeRD 1.0") => {
                    norm(x.trim_start_matches("ZUGFeRD/Factur-X ").trim_start_matches("ZUGFeRD 1.0 "))
                }
                _ => String::new(),
            };
            // „COMFORT“ hieß das EN-16931-Profil in ZUGFeRD 2.0.
            let level = norm(l).replace("COMFORT", if syntax == Syntax::Zugferd1 { "COMFORT" } else { "EN16931" });
            if !actual.is_empty() && level != actual {
                let t = format!("Die PDF-Metadaten nennen das Profil „{l}“, das XML aber {}.", plan.profile);
                // Nur eine Soll-Vorschrift (BR-HYBRID-15)
                add(Severity::Warning, "XMP", t);
            }
        }
    }
    if let Some(f) = &p.xmp_file
        && *f != p.xml_name
    {
        let t = format!("Die PDF-Metadaten nennen die Datei „{f}“, eingebettet ist „{}“.", p.xml_name);
        // Nur eine Soll-Vorschrift (BR-HYBRID-14)
        add(Severity::Warning, "XMP", t);
    }
    if !matches!(p.relationship.as_deref(), Some("Alternative" | "Data" | "Source")) {
        let r = p.relationship.as_deref().unwrap_or("fehlt");
        add(Severity::Warning, "AFRelationship", format!("Beziehung des XML zum PDF (AFRelationship): {r}; üblich ist „Alternative“."));
    }
}

/// Rechenprobe für ZUGFeRD 1.0, dessen Regelwerk keine Summen prüft
fn arithmetic(inv: &Invoice, c: &mut Collector) {
    let d = |t: &Option<String>| t.as_deref().and_then(|s| parse_decimal(s).ok());
    let zero = || BigDecimal::from(0);
    let t = &inv.totals;
    let mut same = |what: &str, stated: Option<BigDecimal>, calc: BigDecimal| {
        if let Some(s) = stated
            && (&s - &calc).abs() > BigDecimal::new(1.into(), 2)
        {
            let calc = calc.round(2);
            // Nur Warnung: Es gibt dazu keine amtliche Regel, und ältere Dateien weichen teils bewusst ab.
            c.add(Severity::Warning, "Rechenprobe", "Summe", format!("{what}: angegeben {s}, berechnet {calc}."), None);
        }
    };
    if !inv.lines.is_empty() {
        same("Summe der Positionen", d(&t.lines), inv.lines.iter().filter_map(|l| d(&l.net)).sum());
    }
    if let Some(l) = d(&t.lines) {
        let calc = l - d(&t.allowances).unwrap_or_else(zero) + d(&t.charges).unwrap_or_else(zero);
        same("Gesamtbetrag ohne Umsatzsteuer", d(&t.net), calc);
    }
    if !inv.taxes.is_empty() {
        same("Umsatzsteuerbetrag", d(&t.tax), inv.taxes.iter().filter_map(|x| d(&x.amount)).sum());
    }
    for x in &inv.taxes {
        if let (Some(b), Some(r)) = (d(&x.base), d(&x.rate)) {
            let label = format!("Umsatzsteuer {r} % auf {b}");
            same(&label, d(&x.amount), b * r / BigDecimal::from(100));
        }
    }
    if let (Some(n), Some(x)) = (d(&t.net), d(&t.tax)) {
        same("Gesamtbetrag mit Umsatzsteuer", d(&t.gross), n + x);
    }
    if let Some(g) = d(&t.gross) {
        same("Zahlbetrag", d(&t.due), g - d(&t.prepaid).unwrap_or_else(zero));
    }
}
