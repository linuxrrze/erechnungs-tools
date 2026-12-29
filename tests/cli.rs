//! Verhalten des Programms von außen: Exit-Codes, PDF-Eingabe, Ausgabedateien

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_erechnung"))
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data"))
        .output()
        .unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn tmp(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const XR: &str = "valid/standard/01.01a-INVOICE_ubl.xml";

#[test]
fn exit_codes() {
    assert_eq!(run(&["pruefen", XR]).status.code(), Some(0));
    let d = tmp("exit");
    let bad = d.join("falsch.xml");
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(XR)).unwrap();
    // Falscher Zahlbetrag: BR-CO-16
    let (a, rest) = src.split_once("<cbc:PayableAmount currencyID=\"EUR\">").unwrap();
    std::fs::write(&bad, format!("{a}<cbc:PayableAmount currencyID=\"EUR\">9{rest}")).unwrap();
    let o = run(&["pruefen", bad.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    assert!(out(&o).contains("BR-CO-16"), "{}", out(&o));
    let none = d.join("keine.xml");
    std::fs::write(&none, "<html/>").unwrap();
    assert_eq!(run(&["pruefen", none.to_str().unwrap()]).status.code(), Some(2));
    assert_eq!(run(&["pruefen", XR, none.to_str().unwrap()]).status.code(), Some(2));
}

#[test]
fn hybrid_pdfs() {
    let o = out(&run(&["zeigen", "pdf/zugferd_2p0_EN16931_Einfach.pdf"]));
    assert!(o.contains("Rechnung 471102") && o.contains("529,87 €") && o.contains("Gültig"), "{o}");
    let o = out(&run(&["zeigen", "pdf/ZUGFeRD_1p0_BASIC_Einfach.pdf"]));
    assert!(o.contains("235,62 €") && o.contains("ZUGFeRD 1.0 BASIC"), "{o}");
    let o = out(&run(&["pruefen", "pdf/Facture_FR_MINIMUM.pdf"]));
    assert!(o.contains("umsatzsteuerlich nicht als E-Rechnung"), "{o}");
    assert!(out(&run(&["xml", "pdf/zugferd_2p0_EN16931_Einfach.pdf"])).contains("CrossIndustryInvoice"));
}

#[test]
fn html_output() {
    let d = tmp("html");
    let src = d.join("r.xml");
    // Inhalte aus der Rechnung dürfen kein HTML werden.
    let xml = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(XR)).unwrap();
    let (a, b) = xml.split_once("</cbc:Note>").unwrap();
    std::fs::write(&src, format!("{a}&lt;script&gt;alert(1)&lt;/script&gt;</cbc:Note>{b}")).unwrap();
    let src = src.to_str().unwrap();
    assert!(run(&["html", src]).status.success());
    let page = std::fs::read_to_string(d.join("r.html")).unwrap();
    assert!(page.contains("&lt;script&gt;") && !page.contains("<script"));
    assert!(run(&["html", src]).status.success(), "eigene Ausgabe darf ersetzt werden");
    std::fs::write(d.join("r.html"), "fremd").unwrap();
    assert_eq!(run(&["html", src]).status.code(), Some(2));
    assert_eq!(std::fs::read_to_string(d.join("r.html")).unwrap(), "fremd");
}

#[test]
fn attachments_stay_in_folder() {
    let d = tmp("anhaenge");
    let src = d.join("r.xml");
    std::fs::write(
        &src,
        r#"<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2" xmlns:a="x" xmlns:b="y">
        <a:AdditionalDocumentReference><b:ID>1</b:ID><a:Attachment>
        <b:EmbeddedDocumentBinaryObject mimeCode="text/csv" filename="../../boese.csv">YQ==</b:EmbeddedDocumentBinaryObject>
        </a:Attachment></a:AdditionalDocumentReference></Invoice>"#,
    )
    .unwrap();
    let target = d.join("ziel");
    assert!(run(&["anhaenge", src.to_str().unwrap(), "-o", target.to_str().unwrap()]).status.success());
    assert_eq!(std::fs::read(target.join("boese.csv")).unwrap(), b"a");
}

/// PDF mit eingebettetem XML, ohne PDF/A-Kennung und ohne ZUGFeRD-Metadaten
fn plain_pdf(xml: &str, name: &str, target: &Path) {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut d = Document::with_version("1.7");
    let file = d.add_object(Stream::new(dictionary! { "Type" => "EmbeddedFile" }, xml.as_bytes().to_vec()));
    let spec = d.add_object(dictionary! {
        "Type" => "Filespec", "F" => Object::string_literal(name), "UF" => Object::string_literal(name),
        "AFRelationship" => "Alternative", "EF" => dictionary! { "F" => file },
    });
    let pages = d.add_object(dictionary! { "Type" => "Pages", "Kids" => Vec::<Object>::new(), "Count" => 0 });
    let root = d.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages, "AF" => vec![spec.into()],
        "Names" => dictionary! { "EmbeddedFiles" => dictionary! {
            "Names" => vec![Object::string_literal(name), spec.into()] } },
    });
    d.trailer.set("Root", root);
    d.save(target).unwrap();
}

#[test]
fn pdf_envelope_severity() {
    let d = tmp("huelle");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/valid/standard/01.01a-INVOICE_uncefact.xml");
    let xml = std::fs::read_to_string(src).unwrap();
    let check = |xml: &str, name: &str| {
        let f = d.join("r.pdf");
        plain_pdf(xml, name, &f);
        let o = run(&["pruefen", f.to_str().unwrap()]);
        (o.status.code(), out(&o))
    };
    // XRechnung mit beliebigem Namen in einem PDF: Das XML zählt.
    let (code, o) = check(&xml, "ec26_ATT_0.xml");
    assert!(code == Some(0) && o.contains("Warnung Hülle") && !o.contains("Fehler "), "{o}");
    // Als ZUGFeRD erkennbar, Inland: Mängel der Hülle sind Warnungen.
    let (code, o) = check(&xml, "xrechnung.xml");
    assert!(code == Some(0) && o.contains("Warnung XMP") && o.contains("Warnung PDF/A"), "{o}");
    // Außerhalb Deutschlands gelten die Regeln der Spezifikation unverändert.
    let (code, o) = check(&xml.replace("<ram:CountryID>DE<", "<ram:CountryID>FR<"), "xrechnung.xml");
    assert!(code == Some(1) && o.contains("Fehler XMP"), "{o}");
    // Fehler im XML bleiben Fehler.
    let (a, b) = xml.split_once("<ram:DuePayableAmount>").unwrap();
    let (code, o) = check(&format!("{a}<ram:DuePayableAmount>9{b}"), "ec26_ATT_0.xml");
    assert!(code == Some(1) && o.contains("BR-CO-16"), "{o}");
}

#[test]
fn list_of_checks() {
    let list = |f: &str| {
        let o = run(&["pruefen", "--alle", "--json", f]);
        serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap()[0]["report"].clone()
    };
    let status = |r: &serde_json::Value, id: &str| {
        let c = r["checks"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("{id} fehlt"));
        c["status"].as_str().unwrap().to_string()
    };
    let r = list(XR);
    assert_eq!(status(&r, "BR-CO-16"), "passed");
    assert_eq!(status(&r, "XSD"), "passed");
    assert_eq!(status(&r, "Signatur"), "not_applicable");
    // Jede Regel der Regelwerke steht in der Liste.
    let rules = |r: &serde_json::Value, s: &str| r["checks"].as_array().unwrap().iter().filter(|c| c["source"] == s).count();
    let n = rules(&r, "EN 16931 (CEN, UBL)");
    assert!(n > 900 && r["performed"].to_string().contains(&format!("EN 16931 (CEN, UBL): {n} Regeln")));

    // Liste und Meldungen stimmen überein, auch bei Fehlern und unterzeichneten Rechnungen.
    let d = tmp("liste");
    let bad = d.join("r.xml");
    let xml = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(XR)).unwrap();
    let (a, b) = xml.split_once("<cbc:PayableAmount currencyID=\"EUR\">").unwrap();
    let xml = format!("{a}<cbc:PayableAmount currencyID=\"EUR\">9{b}");
    let (a, b) = xml.rsplit_once("</").unwrap();
    std::fs::write(&bad, format!("{a}<Signature xmlns=\"http://www.w3.org/2000/09/xmldsig#\"/></{b}")).unwrap();
    let r = list(bad.to_str().unwrap());
    assert_eq!(status(&r, "BR-CO-16"), "error");
    assert_eq!(status(&r, "XSD"), "error");
    assert_eq!(status(&r, "Unversehrtheit"), "unchecked");
    for f in r["findings"].as_array().unwrap().iter().filter(|f| f["severity"] == "error") {
        assert_eq!(status(&r, f["id"].as_str().unwrap()), "error");
    }

    // Ohne die Option bleibt die Ausgabe wie bisher.
    assert!(!out(&run(&["pruefen", "--json", XR])).contains("\"checks\""));
    assert!(out(&run(&["pruefen", "--alle", XR])).lines().any(|l| l.starts_with("bestanden") && l.contains("BR-CO-16")));
}

fn data(f: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(f)).unwrap()
}

#[test]
fn signatures() {
    let show = |args: &[&str]| out(&run(&[&["pruefen"], args].concat())).split_whitespace().collect::<Vec<_>>().join(" ");
    for (f, by) in [
        ("signatur/UBL-Invoice-2.0-Enveloped.xml", "UBL TC (OASIS)"),
        ("signatur/xml-xades-rsa-ubl.xml", "Signatur-Test rsa"),
        ("signatur/xml-p384-cii.xml", "Signatur-Test p384"),
        ("signatur/xml-rsa-exc-cii.xml", "Signatur-Test rsa"),
        ("signatur/pdf-p256-sha256.pdf", "Signatur-Test p256"),
        ("signatur/pdf-rsa-pss.pdf", "Signatur-Test rsa"),
        ("signatur/pdf-bp256-sha256.pdf", "Signatur-Test bp256"),
    ] {
        let o = show(&[f]);
        assert!(o.contains("Inhalt unverändert, signiert") && o.contains(by) && !o.contains("Signatur ungültig"), "{f}: {o}");
    }
    // Der Erweiterungsbereich mit der Signatur ist kein Schemafehler.
    // (KoSIT verbietet leere Elemente auch dort, deshalb ist eine so signierte XRechnung trotzdem ungültig.)
    assert!(!show(&["signatur/xml-xades-rsa-ubl.xml"]).contains("Fehler XSD"));
    assert_eq!(run(&["pruefen", "signatur/xml-p384-cii.xml"]).status.code(), Some(1));
    assert!(!show(&["signatur/UBL-Invoice-2.0-Enveloped.xml"]).contains("AnExtension"));
    // Zweite Unterschrift: Die erste deckt nicht mehr die ganze Datei ab.
    assert!(show(&["signatur/pdf-zwei.pdf"]).contains("Nach dem Signieren wurde die Datei ergänzt"));
    for f in ["signatur/BAD-pdf-geaendert.pdf", "signatur/BAD-xml-betrag.xml"] {
        let o = show(&[f]);
        assert!(o.contains("Fehler Unversehrtheit") && o.contains("nach dem Signieren verändert"), "{f}: {o}");
    }
    // Abgesetzte Signaturen, passend und zu einer anderen Rechnung
    let d = ["signatur/UBL-Invoice-2.0-Detached.xml", "--signatur", "signatur/UBL-Invoice-2.0-Detached-Signature.xml"];
    assert!(show(&d).contains("signiert am 26.11.2010"));
    assert!(show(&[XR, "--signatur", "signatur/01.01a.p7s"]).contains("Inhalt unverändert"));
    let other = "valid/standard/01.02a-INVOICE_ubl.xml";
    assert!(show(&[other, "--signatur", "signatur/01.01a.p7s"]).contains("Fehler Unversehrtheit"));
}

/// Nach dem Signieren angehängte neue Rechnungsdaten müssen auffallen.
#[test]
fn replaced_invoice_in_signed_pdf() {
    let d = tmp("ersetzt");
    let raw = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/signatur/pdf-p256-sha256.pdf")).unwrap();
    let prev = lopdf::Document::load_mem(&raw).unwrap();
    let mut inc = lopdf::IncrementalDocument::create_from(raw, prev.clone());
    let (id, s) = prev
        .objects
        .iter()
        .find_map(|(id, o)| {
            let s = o.as_stream().ok()?;
            let c = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
            String::from_utf8(c).ok().filter(|c| c.contains("CrossIndustryInvoice>")).map(|c| (*id, c))
        })
        .unwrap();
    let xml = s.replace("529.87", "929.87");
    assert_ne!(xml, s);
    let new = lopdf::Stream::new(lopdf::dictionary! { "Type" => "EmbeddedFile" }, xml.into_bytes());
    inc.new_document.objects.insert(id, lopdf::Object::Stream(new));
    let f = d.join("r.pdf");
    inc.save(&f).unwrap();
    let o = out(&run(&["pruefen", f.to_str().unwrap()]));
    assert!(o.contains("Fehler Unversehrtheit") && o.contains("Rechnungsdaten"), "{o}");
}

fn repaired(xml: &str, dir: &Path, extra: &[&str]) -> (Option<i32>, String, PathBuf) {
    let f = dir.join("r.xml");
    let target = dir.join("r-repariert.xml");
    std::fs::write(&f, xml).unwrap();
    let _ = std::fs::remove_file(&target);
    let o = run(&[&["reparieren", f.to_str().unwrap()], extra].concat());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), xml, "Original verändert");
    (o.status.code(), out(&o) + &String::from_utf8_lossy(&o.stderr), target)
}

#[test]
fn repair_formal_errors() {
    let d = tmp("reparatur");
    let json = |f: &Path| out(&run(&["zeigen", "--json", f.to_str().unwrap()]));
    let ubl = data(XR);
    let cii = data("valid/standard/01.01a-INVOICE_uncefact.xml");
    let swap = |s: &str, a: &str, b: &str| {
        assert!(s.contains(a), "{a} fehlt");
        s.replacen(a, b, 1)
    };
    // Elemente vertauschen: IssueDate vor ID
    let (a, rest) = ubl.split_once("<cbc:ID>").unwrap();
    let (id, rest) = rest.split_once("</cbc:ID>").unwrap();
    let (date, rest) = rest.split_once("</cbc:IssueDate>").unwrap();
    let disorder = format!("{a}{date}</cbc:IssueDate><cbc:ID>{id}</cbc:ID>{rest}");
    let day = date.trim().trim_start_matches("<cbc:IssueDate>").to_string();
    let p: Vec<&str> = day.split('-').collect();
    let cases = [
        ("Reihenfolge", disorder, &ubl),
        ("Datum", swap(&ubl, &format!("<cbc:IssueDate>{day}"), &format!("<cbc:IssueDate>{}.{}.{}", p[2], p[1], p[0])), &ubl),
        ("currencyID", ubl.replace("currencyID=\"EUR\"", "currencyID=\"eur\""), &ubl),
        ("Leerraum", swap(&ubl, "<cbc:DocumentCurrencyCode>EUR", "<cbc:DocumentCurrencyCode> EUR "), &ubl),
        ("Leeres Element", swap(&ubl, "<cbc:DocumentCurrencyCode>", "<cbc:Note/><cbc:DocumentCurrencyCode>"), &ubl),
        ("Leerraum vor dem XML", format!("\n {ubl}"), &ubl),
        ("Geschäftsprozess", {
            let (a, b) = cii.split_once("<ram:BusinessProcessSpecifiedDocumentContextParameter>").unwrap();
            format!("{a}{}", b.split_once("</ram:BusinessProcessSpecifiedDocumentContextParameter>").unwrap().1)
        }, &cii),
    ];
    for (what, broken, original) in cases {
        let (code, o, target) = repaired(&broken, &d, &[]);
        assert!(code == Some(0) && o.contains(what), "{what}: {o}");
        let good = d.join("original.xml");
        std::fs::write(&good, original).unwrap();
        assert_eq!(json(&target), json(&good), "{what}: Inhalt hat sich geändert");
    }
    let (_, o, target) = repaired(&swap(&ubl, "<cbc:RegistrationName>", "<cbc:RegistrationName>A & B "), &d, &[]);
    assert!(o.contains("(&)") && json(&target).contains("A & B "), "{o}");

    // Dezimalkomma
    let (a, rest) = ubl.split_once("<cbc:PayableAmount currencyID=\"EUR\">").unwrap();
    let (amount, rest) = rest.split_once('<').unwrap();
    let comma = format!("{a}<cbc:PayableAmount currencyID=\"EUR\">{}<{rest}", amount.replace('.', ","));
    assert_ne!(comma, ubl);
    let (code, o, _) = repaired(&comma, &d, &[]);
    assert!(code == Some(0) && o.contains("PayableAmount"), "{o}");
}

#[test]
fn repair_invents_nothing() {
    let d = tmp("erfinden");
    let ubl = data(XR);
    // Falscher Betrag: keine Änderung, keine Datei
    let (a, b) = ubl.split_once("<cbc:PayableAmount currencyID=\"EUR\">").unwrap();
    let (code, o, target) = repaired(&format!("{a}<cbc:PayableAmount currencyID=\"EUR\">9{b}"), &d, &[]);
    assert!(code == Some(1) && o.contains("Nichts gefunden") && !target.exists(), "{o}");

    // Fehlende Leitweg-ID nur nach Vorgabe
    let (a, b) = ubl.split_once("<cbc:BuyerReference>").unwrap();
    let without = format!("{a}{}", b.split_once("</cbc:BuyerReference>").unwrap().1);
    assert_eq!(repaired(&without, &d, &[]).0, Some(1));
    let (code, o, target) = repaired(&without, &d, &["--setze", "BT-10=04011000-12345-34"]);
    assert!(code == Some(0) && std::fs::read_to_string(target).unwrap().contains(">04011000-12345-34</cbc:BuyerReference>"), "{o}");
    // Vorhandenes wird nicht ersetzt, Signiertes nicht angefasst.
    assert_eq!(repaired(&ubl, &d, &["--setze", "BT-10=X"]).0, Some(2));
    let (code, o, _) = repaired(&data("signatur/xml-p384-cii.xml"), &d, &[]);
    assert!(code == Some(2) && o.contains("signiert"), "{o}");
}

#[test]
fn repair_pdf_envelope() {
    let d = tmp("huelle-reparatur");
    let xml = data("valid/standard/01.01a-INVOICE_uncefact.xml");
    let f = d.join("r.pdf");
    plain_pdf(&xml, "ec26_ATT_0.xml", &f);
    let o = out(&run(&["reparieren", f.to_str().unwrap()]));
    assert!(o.contains("„xrechnung.xml“") && o.contains("Profil XRECHNUNG"), "{o}");
    let new = d.join("r-repariert.pdf");
    let o = out(&run(&["pruefen", new.to_str().unwrap()]));
    // Die PDF/A-Eigenschaft lässt sich nicht herbeischreiben.
    assert!(o.contains("Warnung PDF/A") && !o.contains("Hülle") && !o.contains("XMP") && !o.contains("Dateiname"), "{o}");
    let inner = |p: &Path| out(&run(&["zeigen", "--json", p.to_str().unwrap()]));
    assert_eq!(inner(&new), inner(&f));
    // Ein zweiter Lauf überschreibt nichts.
    assert_eq!(run(&["reparieren", f.to_str().unwrap()]).status.code(), Some(2));
}

/// Die Oberfläche antwortet nur mit Schlüssel, vom eigenen Rechner und auf eigene Anfragen.
#[test]
fn browser_interface() {
    use base64::Engine;
    use std::io::{BufRead, BufReader, Read, Write};
    let mut p = Command::new(env!("CARGO_BIN_EXE_erechnung"))
        .args(["gui", "--kein-browser"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut stdout = BufReader::new(p.stdout.take().unwrap());
    stdout.read_line(&mut line).unwrap();
    let (host, token) = line.trim().split_once("http://").unwrap().1.split_once('/').unwrap();
    let ask = |method: &str, path: &str, host_header: &str, extra: &str, body: &str| {
        let mut s = std::net::TcpStream::connect(host).unwrap();
        let n = body.len();
        write!(s, "{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n{extra}Content-Length: {n}\r\n\r\n{body}").unwrap();
        let mut o = String::new();
        s.read_to_string(&mut o).unwrap();
        o
    };
    let json = "Content-Type: application/json\r\n";
    let post = |action: &str, body: &str| ask("POST", &format!("/{token}{action}"), host, json, body);
    let status = |o: &str| o.split(' ').nth(1).unwrap().to_string();

    let home = ask("GET", &format!("/{token}"), host, "", "");
    assert!(status(&home) == "200" && home.contains("script-src 'self'"), "{home}");
    assert_eq!(status(&ask("GET", "/", host, "", "")), "404");
    assert_eq!(status(&ask("GET", &format!("/{token}"), "evil.example", "", "")), "403");
    let foreign = format!("{json}Origin: http://evil.example\r\n");
    assert_eq!(status(&ask("POST", &format!("/{token}pruefen"), host, &foreign, "{}")), "403");
    assert_eq!(status(&ask("POST", &format!("/{token}ende"), host, "Content-Type: text/plain\r\n", "")), "415");

    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let xml = data(XR);
    let o = post("pruefen", &format!("{{\"data\":\"{}\"}}", b64(&xml)));
    assert!(o.contains("\"valid\":true") && o.contains("\"missing\":[]"), "{}", &o[..500]);
    let broken = xml.replacen("<cbc:DocumentCurrencyCode>", "<cbc:Note/><cbc:DocumentCurrencyCode>", 1);
    let o = post("reparieren", &format!("{{\"data\":\"{}\"}}", b64(&broken)));
    assert!(o.contains("Leeres Element Note entfernt") && o.contains("\"valid\":true"), "{o}");
    let o = post("reparieren", &format!("{{\"data\":\"{}\",\"signature\":\"eA==\"}}", b64(&broken)));
    assert!(o.contains("Signaturdatei"), "{o}");
    assert!(post("pruefen", "{").contains("\"error\""));

    post("ende", "{}");
    assert!(p.wait().unwrap().success());
}

/// Die Beispiele aus der Anleitung in README.md
#[test]
fn readme_examples() {
    let good = "../../docs/beispiele/rechnung.xml";
    let bad = "../../docs/beispiele/rechnung-fehlerhaft.xml";
    assert!(out(&run(&["pruefen", good])).starts_with("Gültig\n"));
    let readme = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md")).unwrap();
    let o = out(&run(&["reparieren", bad, "--probe", "--setze", "BT-10=04011000-12345-34"]));
    assert!(o.contains("Nachher: Gültig") && readme.contains(o.trim()), "{o}");
    let o = out(&run(&["pruefen", bad]));
    assert!(readme.contains(o.split("\n\nFehler PEPPOL").next().unwrap()), "{o}");
}
