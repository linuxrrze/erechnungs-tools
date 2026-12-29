//! Misst die Laufzeit der Prüfschritte: cargo run --release --example timing -- DATEI
use erechnung::{check, input};
use std::time::Instant;
fn main() {
    let path = std::env::args().nth(1).expect("DATEI");
    let t = Instant::now();
    let i = input::load(path.as_ref()).unwrap();
    let doc = roxmltree::Document::parse(&i.xml).unwrap();
    println!("{:>7.0?}  XML lesen", t.elapsed());
    let t = Instant::now();
    let x = check::load_xsd("ubl").unwrap();
    println!("{:>7.0?}  XSD laden", t.elapsed());
    let t = Instant::now();
    x.validate(doc.root_element());
    println!("{:>7.0?}  XSD prüfen", t.elapsed());
    for n in ["EN16931-UBL", "PEPPOL-UBL"] {
        let t = Instant::now();
        let s = check::load_schematron(n).unwrap();
        println!("{:>7.0?}  {n} laden", t.elapsed());
        let t = Instant::now();
        let mut slow = vec![];
        s.validate_timed(doc.root(), &mut |label, d| slow.push((d, label.to_string())));
        println!("{:>7.0?}  {n} prüfen", t.elapsed());
        slow.sort_by(|a, b| b.cmp(a));
        for (d, l) in slow.iter().take(8) {
            println!("          {d:>7.0?} {}", l.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(150).collect::<String>());
        }
    }
}
