//! Gibt je Datei das Ergebnis der Signaturprüfung aus: cargo run --release --example signaturen -- DATEIEN
use erechnung::{input, signature};

fn main() {
    for f in std::env::args().skip(1) {
        let raw = std::fs::read(&f).unwrap();
        if raw.starts_with(b"<") {
            let text = String::from_utf8(raw).unwrap();
            let doc = roxmltree::Document::parse(&text).unwrap();
            println!("{f}\t{:?}", signature::xml(&doc).iter().map(|s| &s.integrity).collect::<Vec<_>>());
            continue;
        }
        let Ok(doc) = lopdf::Document::load_mem(&raw) else {
            println!("{f}\tPDF nicht lesbar");
            continue;
        };
        let r: Vec<_> = input::signature_fields(&doc).iter().map(|s| signature::pdf(&raw, s, &|_| true).integrity).collect();
        println!("{f}\t{r:?}");
    }
}
