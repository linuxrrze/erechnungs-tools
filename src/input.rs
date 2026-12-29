//! Liest XML-Dateien und PDF-Dateien mit eingebetteter Rechnung.

use crate::signature::PdfSignature;
use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object};
use std::path::Path;

/// Dateinamen, die ZUGFeRD, Factur-X und XRechnung für das eingebettete XML vorschreiben
const KNOWN_NAMES: [&str; 4] = ["factur-x.xml", "xrechnung.xml", "zugferd-invoice.xml", "zugferd_invoice.xml"];

pub struct Input {
    pub xml: String,
    pub pdf: Option<PdfInfo>,
    /// Die Zeichenkodierung ist unbekannt oder passt nicht zum Inhalt.
    pub encoding_errors: bool,
    /// Unveränderter Inhalt der Datei
    pub raw: Vec<u8>,
}

#[derive(Default)]
pub struct PdfInfo {
    pub xml_name: String,
    /// Weitere eingebettete Dateien
    pub files: Vec<(String, Vec<u8>)>,
    /// Anzahl eingebetteter XML-Dateien, die wie eine Rechnung aussehen
    pub invoice_count: usize,
    pub relationship: Option<String>,
    pub pdfa_part: Option<String>,
    pub pdfa_conformance: Option<String>,
    pub xmp_level: Option<String>,
    pub xmp_file: Option<String>,
    pub signatures: Vec<PdfSignature>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Syntax {
    UblInvoice,
    UblCreditNote,
    Cii,
    Zugferd1,
}

impl Syntax {
    pub fn label(self) -> &'static str {
        match self {
            Syntax::UblInvoice => "UBL 2.1 Invoice",
            Syntax::UblCreditNote => "UBL 2.1 CreditNote",
            Syntax::Cii => "UN/CEFACT CII",
            Syntax::Zugferd1 => "ZUGFeRD 1.0 (CrossIndustryDocument)",
        }
    }
}

pub fn detect(root: roxmltree::Node) -> Result<Syntax> {
    let ns = root.tag_name().namespace().unwrap_or("");
    Ok(match (root.tag_name().name(), ns) {
        ("Invoice", "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2") => Syntax::UblInvoice,
        ("CreditNote", "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2") => Syntax::UblCreditNote,
        ("CrossIndustryInvoice", n) if n.starts_with("urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:") => {
            Syntax::Cii
        }
        ("CrossIndustryDocument", n) if n.starts_with("urn:ferd:CrossIndustryDocument:invoice:") => Syntax::Zugferd1,
        (name, ns) => {
            let known = match name {
                "FatturaElettronica" => " (italienische FatturaPA)",
                "SCRDMCCBDACIOMessageStructure" => " (Bestellung im Format Order-X)",
                "Invoice" if ns.contains("ebinterface") => " (österreichisches ebInterface)",
                "Order" | "OrderResponse" | "DespatchAdvice" => " (UBL, aber keine Rechnung)",
                _ => "",
            };
            let ns = if ns.is_empty() { "ohne Namensraum".to_string() } else { format!("Namensraum {ns}") };
            bail!("keine unterstützte E-Rechnung: Wurzelelement <{name}>, {ns}{known}")
        }
    })
}

pub fn load(path: &Path) -> Result<Input> {
    let bytes = std::fs::read(path).with_context(|| format!("{} nicht lesbar", path.display()))?;
    parse(&bytes)
}

pub fn parse(bytes: &[u8]) -> Result<Input> {
    let head = &bytes[..bytes.len().min(1024)];
    if head.windows(5).any(|w| w == b"%PDF-") {
        return pdf(bytes);
    }
    if head.starts_with(b"PK\x03\x04") {
        bail!("ZIP-Archiv: bitte zuerst entpacken und die XML- oder PDF-Datei angeben");
    }
    let (xml, encoding_errors) = decode(bytes);
    if !xml.trim_start().starts_with('<') {
        bail!("weder XML noch PDF");
    }
    Ok(Input { xml, pdf: None, encoding_errors, raw: bytes.to_vec() })
}

/// Zeichenkodierung aus BOM oder XML-Deklaration
fn decode(bytes: &[u8]) -> (String, bool) {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned();
    let label = head
        .split_once("?>")
        .and_then(|(d, _)| d.split_once("encoding"))
        .and_then(|(_, r)| r.split(['"', '\'']).nth(1).map(str::to_string));
    let unknown = label.as_ref().is_some_and(|l| encoding_rs::Encoding::for_label(l.as_bytes()).is_none());
    let declared = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        // Eine lesbare Deklaration widerlegt UTF-16.
        .filter(|e| *e != encoding_rs::UTF_16LE && *e != encoding_rs::UTF_16BE);
    let guess = match bytes {
        [b'<', 0, ..] => encoding_rs::UTF_16LE,
        [0, b'<', ..] => encoding_rs::UTF_16BE,
        _ => declared.unwrap_or(encoding_rs::UTF_8),
    };
    let (s, _, bad) = guess.decode(bytes);
    (s.into_owned(), bad || unknown)
}

fn looks_like_invoice(bytes: &[u8]) -> bool {
    let (s, _) = decode(bytes);
    roxmltree::Document::parse(&s).is_ok_and(|d| detect(d.root_element()).is_ok())
}

fn pdf(bytes: &[u8]) -> Result<Input> {
    let mut doc = Document::load_mem(bytes).context("PDF nicht lesbar")?;
    if doc.is_encrypted() && doc.decrypt("").is_err() {
        bail!("PDF ist mit einem Kennwort verschlüsselt");
    }
    let mut files: Vec<(String, Vec<u8>, Option<String>)> = vec![];
    let specs = doc.objects.values().flat_map(|o| {
        let mut v = vec![];
        filespecs(o, 0, &mut v);
        v
    });
    for spec in specs {
        let Some(ef) = get(&doc, spec, b"EF").and_then(|o| o.as_dict().ok()) else { continue };
        let Some(Object::Stream(s)) = get(&doc, ef, b"UF").or_else(|| get(&doc, ef, b"F")) else { continue };
        let name = [&b"UF"[..], b"F"]
            .iter()
            .find_map(|k| get(&doc, spec, k).and_then(|o| o.as_str().ok()))
            .map(pdf_text)
            .unwrap_or_else(|| "unbenannt".into());
        let data = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
        let rel = get(&doc, spec, b"AFRelationship").and_then(|o| o.as_name().ok());
        if !files.iter().any(|f| f.0 == name && f.1 == data) {
            files.push((name, data, rel.map(|r| String::from_utf8_lossy(r).into_owned())));
        }
    }
    let known = |n: &str| KNOWN_NAMES.contains(&n.to_lowercase().as_str());
    let is_xml = |n: &str| n.to_lowercase().ends_with(".xml");
    let invoice: Vec<bool> = files.iter().map(|f| (is_xml(&f.0) || known(&f.0)) && looks_like_invoice(&f.1)).collect();
    let best = (0..files.len())
        .find(|i| known(&files[*i].0) && invoice[*i])
        .or_else(|| (0..files.len()).find(|i| invoice[*i]))
        .or_else(|| (0..files.len()).find(|i| known(&files[*i].0)));
    let Some(best) = best else {
        if files.is_empty() {
            bail!("PDF ohne eingebettete Dateien: eine gewöhnliche PDF-Rechnung ist keine E-Rechnung");
        }
        let names: Vec<_> = files.iter().map(|f| f.0.as_str()).collect();
        bail!("PDF enthält kein Rechnungs-XML, nur: {}", names.join(", "));
    };
    let mut info = PdfInfo { invoice_count: invoice.iter().filter(|b| **b).count(), ..Default::default() };
    xmp(&doc, &mut info);
    info.signatures = signature_fields(&doc);
    let (name, data, rel) = files.remove(best);
    info.xml_name = name;
    info.relationship = rel;
    info.files = files.into_iter().map(|f| (f.0, f.1)).collect();
    let (xml, encoding_errors) = decode(&data);
    Ok(Input { xml, pdf: Some(info), encoding_errors, raw: bytes.to_vec() })
}

/// Sammelt Dateiangaben, auch wenn sie nicht als eigenes Objekt abgelegt sind.
fn filespecs<'a>(o: &'a Object, depth: usize, out: &mut Vec<&'a Dictionary>) {
    if depth > 20 {
        return;
    }
    match o {
        Object::Dictionary(d) => {
            if d.has(b"EF") {
                out.push(d);
            }
            d.iter().for_each(|(_, v)| filespecs(v, depth + 1, out));
        }
        Object::Array(a) => a.iter().for_each(|v| filespecs(v, depth + 1, out)),
        _ => {}
    }
}

/// Unterschriebene Signaturfelder, in der Reihenfolge des signierten Bereichs; reine Zeitstempel zählen nicht.
pub fn signature_fields(doc: &Document) -> Vec<PdfSignature> {
    fn walk<'a>(o: &'a Object, depth: usize, out: &mut Vec<&'a Dictionary>) {
        match o {
            Object::Dictionary(d) => {
                if d.has(b"ByteRange") && d.has(b"Contents") {
                    out.push(d);
                }
                if depth < 20 {
                    d.iter().for_each(|(_, v)| walk(v, depth + 1, out));
                }
            }
            Object::Array(a) if depth < 20 => a.iter().for_each(|v| walk(v, depth + 1, out)),
            _ => {}
        }
    }
    let mut found = vec![];
    doc.objects.values().for_each(|o| walk(o, 0, &mut found));
    let mut v: Vec<PdfSignature> = found
        .into_iter()
        .map(|d| PdfSignature {
            sub_filter: get(doc, d, b"SubFilter")
                .and_then(|o| o.as_name().ok())
                .map_or(String::new(), |n| String::from_utf8_lossy(n).into_owned()),
            byte_range: get(doc, d, b"ByteRange")
                .and_then(|o| o.as_array().ok())
                .map_or(vec![], |a| a.iter().filter_map(|x| x.as_i64().ok()).collect()),
            // D:20240131120000+01'00'
            time: get(doc, d, b"M").and_then(|o| o.as_str().ok()).map(pdf_text).and_then(|t| {
                let t = t.trim_start_matches("D:");
                let t = t.get(..12).filter(|x| x.bytes().all(|b| b.is_ascii_digit()))?;
                Some(format!("{}-{}-{}T{}:{}", &t[..4], &t[4..6], &t[6..8], &t[8..10], &t[10..12]))
            }),
        })
        .filter(|s| s.sub_filter != "ETSI.RFC3161")
        .collect();
    v.sort_by_key(|s| s.byte_range.get(2).zip(s.byte_range.get(3)).map(|(a, b)| a.saturating_add(*b)));
    v.dedup_by(|a, b| a.byte_range == b.byte_range);
    v
}

fn get<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let o = d.get(key).ok()?;
    doc.dereference(o).ok().map(|x| x.1)
}

pub fn pdf_text(b: &[u8]) -> String {
    match b {
        [0xFE, 0xFF, r @ ..] => encoding_rs::UTF_16BE.decode_without_bom_handling(r).0.into_owned(),
        _ => match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(b).0.into_owned(),
        },
    }
}

fn xmp(doc: &Document, info: &mut PdfInfo) {
    let Some(Object::Stream(s)) = doc.catalog().ok().and_then(|c| get(doc, c, b"Metadata")) else { return };
    let data = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
    let (text, _) = decode(&data);
    let Ok(x) = roxmltree::Document::parse(text.trim_matches(['\0', ' ', '\n', '\r'])) else { return };
    let find = |ns: &str, name: &str| {
        x.descendants().find_map(|n| {
            if n.tag_name().name() == name && n.tag_name().namespace().is_some_and(|u| u.contains(ns)) {
                return n.text().map(|t| t.trim().to_string());
            }
            n.attributes()
                .find(|a| a.name() == name && a.namespace().is_some_and(|u| u.contains(ns)))
                .map(|a| a.value().trim().to_string())
        })
    };
    info.pdfa_part = find("pdfa/ns/id", "part");
    info.pdfa_conformance = find("pdfa/ns/id", "conformance");
    info.xmp_level = find("CrossIndustryDocument", "ConformanceLevel");
    info.xmp_file = find("CrossIndustryDocument", "DocumentFileName");
}
