//! Bereitet das Rechnungsmodell für die Anzeige auf; gemeinsame Grundlage von Text und HTML.

use crate::codes;
use crate::model::{Allowance, Invoice, Line, Party, Period};
use crate::xpath::parse_decimal;
use bigdecimal::BigDecimal;

pub type Row = (String, String);

pub struct View {
    pub title: String,
    pub facts: Vec<Row>,
    pub parties: Vec<(&'static str, Vec<String>)>,
    pub notes: Vec<String>,
    pub lines: Vec<LineView>,
    /// Bezeichnung, Betrag, hervorgehoben
    pub totals: Vec<(String, String, bool)>,
    /// Art, Satz, Grundlage, Betrag, Befreiungsgrund
    pub taxes: Vec<[String; 5]>,
    pub payment: Vec<Row>,
}

pub struct LineView {
    pub id: String,
    pub level: usize,
    pub name: String,
    pub details: Vec<String>,
    pub quantity: String,
    pub price: String,
    pub tax: String,
    pub net: String,
}

/// Zahl in deutscher Schreibweise mit mindestens `min` Nachkommastellen; sonst der Originaltext.
pub fn number(s: &str, min: usize) -> String {
    let Ok(d) = parse_decimal(s) else { return s.to_string() };
    let plain = d.normalized().to_plain_string();
    let (neg, plain) = plain.strip_prefix('-').map_or((false, plain.as_str()), |p| (true, p));
    let (int, frac) = plain.split_once('.').unwrap_or((plain, ""));
    let mut out = String::from(if neg { "-" } else { "" });
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    if !frac.is_empty() || min > 0 {
        out += &format!(",{frac:0<min$}");
    }
    out
}

pub fn date(s: &str) -> String {
    match s.split('-').collect::<Vec<_>>()[..] {
        [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() >= 2 && d.is_char_boundary(2) => {
            format!("{}.{m}.{y}", &d[..2])
        }
        _ => s.to_string(),
    }
}

fn period(p: &Period) -> String {
    let f = |d: &Option<String>| d.as_deref().map_or("…".into(), date);
    format!("{} – {}", f(&p.start), f(&p.end))
}

fn money(s: &str, cur: &str) -> String {
    let cur = if cur == "EUR" { "€" } else { cur };
    format!("{} {cur}", number(s, 2)).trim_end().to_string()
}

/// Betrag mit Vorzeichen seiner Wirkung: Nachlässe und Anzahlungen mindern die Summe.
fn effect(s: &str, reduces: bool, cur: &str) -> String {
    match parse_decimal(s) {
        Ok(d) if reduces => money(&(-d).to_plain_string(), cur),
        _ => money(s, cur),
    }
}

fn party(p: &Party) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    v.extend(p.name.clone());
    v.extend(p.trading_name.clone().filter(|t| Some(t) != p.name.as_ref()));
    v.extend(p.address.clone());
    let place = [&p.country, &p.zip, &p.city].into_iter().flatten().cloned().collect::<Vec<_>>().join(" ");
    if !place.is_empty() {
        v.push(place);
    }
    v.extend(p.region.clone());
    for (label, x) in [
        ("USt-IdNr.", &p.vat_id),
        ("Steuernummer", &p.tax_number),
        ("Registernummer", &p.registration),
        ("Ansprechpartner", &p.contact),
        ("Tel.", &p.phone),
        ("E-Mail", &p.email),
        ("Elektronische Adresse", &p.endpoint),
    ] {
        v.extend(x.as_ref().map(|x| format!("{label}: {x}")));
    }
    v.extend(p.ids.iter().map(|i| format!("Kennung: {i}")));
    v.extend(p.legal_info.clone());
    v
}

fn allowance(a: &Allowance, cur: &str) -> String {
    let mut s = String::from(if a.charge { "Zuschlag" } else { "Nachlass" });
    if let Some(r) = &a.reason {
        s += &format!(" „{r}“");
    }
    if let Some(p) = &a.percent {
        s += &format!(" {} %", number(p, 0));
        if let Some(b) = &a.base {
            s += &format!(" von {}", money(b, cur));
        }
    }
    s
}

fn tax(cat: &Option<String>, rate: &Option<String>) -> String {
    match (cat.as_deref(), rate) {
        (Some("S") | None, Some(r)) => format!("{} %", number(r, 0)),
        (Some(c), Some(r)) if parse_decimal(r).is_ok_and(|d| d != BigDecimal::from(0)) => format!("{c} {} %", number(r, 0)),
        (Some(c), _) => c.to_string(),
        _ => String::new(),
    }
}

fn line(l: &Line, cur: &str) -> LineView {
    let mut details: Vec<String> = vec![];
    details.extend(l.description.clone().filter(|d| Some(d) != l.name.as_ref()));
    details.extend(l.notes.clone());
    for (label, x) in [("Art.-Nr.", &l.seller_id), ("Art.-Nr. Käufer", &l.buyer_id), ("GTIN/Kennung", &l.standard_id)] {
        details.extend(x.as_ref().map(|x| format!("{label}: {x}")));
    }
    details.extend(l.attributes.iter().map(|(k, v)| format!("{k}: {v}")));
    details.extend(l.period.as_ref().map(|p| format!("Zeitraum: {}", period(p))));
    if let Some(g) = l.gross_price.as_ref().filter(|g| parse_decimal(g).ok() != l.price.as_deref().and_then(|p| parse_decimal(p).ok())) {
        details.push(format!("Listenpreis: {}", money(g, cur)));
    }
    for a in &l.allowances {
        let amount = a.amount.as_deref().map_or(String::new(), |x| effect(x, !a.charge, cur));
        details.push(format!("{}: {amount}", allowance(a, cur)));
    }
    // Reine Textpositionen haben nur eine Bemerkung.
    let name = l.name.clone().unwrap_or_else(|| {
        if details.is_empty() { "(ohne Bezeichnung)".into() } else { details.remove(0) }
    });
    let unit = l.unit.as_deref().map_or("", codes::unit);
    let mut price = l.price.as_deref().map_or(String::new(), |p| money(p, cur));
    if let Some(b) = l.price_base.as_ref().filter(|b| parse_decimal(b).is_ok_and(|d| d != BigDecimal::from(1))) {
        price += &format!(" je {} {unit}", number(b, 0));
    }
    LineView {
        id: l.id.clone().unwrap_or_default(),
        level: l.level,
        name,
        details,
        quantity: l.quantity.as_deref().map_or(String::new(), |q| format!("{} {unit}", number(q, 0)).trim().into()),
        price: price.trim_end().to_string(),
        tax: tax(&l.tax_category, &l.tax_rate),
        net: l.net.as_deref().map_or(String::new(), |n| money(n, cur)),
    }
}

pub fn build(i: &Invoice) -> View {
    let cur = i.currency.as_deref().unwrap_or("");
    let kind = i.type_code.as_deref().map_or("Rechnung", codes::invoice_type);
    let mut facts: Vec<Row> = vec![];
    let mut fact = |l: &str, v: Option<String>| facts.extend(v.map(|v| (l.to_string(), v)));
    fact("Rechnungsdatum", i.issue_date.as_deref().map(date));
    fact("Fällig am", i.due_date.as_deref().map(date));
    fact("Lieferdatum", i.delivery_date.as_deref().map(date));
    fact("Leistungszeitraum", i.period.as_ref().map(period));
    fact("Steuerzeitpunkt", i.tax_point_date.as_deref().map(date));
    fact("Käuferreferenz / Leitweg-ID", i.buyer_reference.clone());
    fact("Bestellnummer", i.order_reference.clone());
    fact("Auftragsnummer", i.sales_order_reference.clone());
    fact("Vertragsnummer", i.contract_reference.clone());
    fact("Projekt", i.project_reference.clone());
    fact("Vergabenummer", i.tender_reference.clone());
    fact("Lieferschein", i.despatch_reference.clone());
    fact("Wareneingang", i.receipt_reference.clone());
    fact("Buchungsreferenz", i.accounting_reference.clone());
    for p in &i.preceding_invoices {
        let d = p.date.as_deref().map_or(String::new(), |d| format!(" vom {}", date(d)));
        fact("Vorausgegangene Rechnung", Some(format!("{}{d}", p.number)));
    }

    let mut parties = vec![("Verkäufer", party(&i.seller)), ("Käufer", party(&i.buyer))];
    for (l, p) in [
        ("Lieferanschrift", &i.ship_to),
        ("Zahlungsempfänger", &i.payee),
        ("Steuervertreter des Verkäufers", &i.tax_representative),
    ] {
        parties.extend(p.as_ref().map(|p| (l, party(p))).filter(|x| !x.1.is_empty()));
    }

    let t = &i.totals;
    let mut totals = vec![];
    let mut total = |l: &str, v: &Option<String>, bold: bool, reduces: bool| {
        if let Some(v) = v {
            totals.push((l.to_string(), effect(v, reduces, cur), bold));
        }
    };
    total("Summe der Positionen", &t.lines, false, false);
    for a in &i.allowances {
        total(&allowance(a, cur), &a.amount, false, !a.charge);
    }
    let nonzero = |v: &Option<String>| v.clone().filter(|x| parse_decimal(x).map_or(true, |d| d != BigDecimal::from(0)));
    if i.allowances.is_empty() {
        total("Nachlässe", &nonzero(&t.allowances), false, true);
        total("Zuschläge", &nonzero(&t.charges), false, false);
    }
    total("Gesamtbetrag ohne USt.", &t.net, false, false);
    total("Umsatzsteuer", &t.tax, false, false);
    total("Gesamtbetrag mit USt.", &t.gross, true, false);
    total("Bereits gezahlt", &nonzero(&t.prepaid), false, true);
    total("Rundung", &t.rounding, false, false);
    total("Zahlbetrag", &t.due, true, false);
    if let (Some(v), Some(c)) = (&t.tax_in_tax_currency, &i.tax_currency) {
        totals.push((format!("Umsatzsteuer in {c}"), money(v, c), false));
    }

    let mut payment: Vec<Row> = vec![];
    for p in &i.payments {
        let mut add = |l: &str, v: Option<String>| payment.extend(v.map(|v| (l.to_string(), v)));
        let code = p.code.as_deref().map(|c| match codes::payment(c) {
            "" => format!("Code {c}"),
            x => x.to_string(),
        });
        add("Zahlungsart", code);
        add("Hinweis", p.text.clone());
        add("Kontoinhaber", p.account_name.clone());
        add("IBAN / Konto", p.iban.clone());
        add("BIC", p.bic.clone());
        add("Karte", p.card.clone());
        add("Mandatsreferenz", p.mandate.clone());
        add("Gläubiger-ID", p.creditor_id.clone());
        add("Belastetes Konto", p.debited_iban.clone());
    }
    payment.extend(i.remittance.clone().map(|r| ("Verwendungszweck".into(), r)));
    payment.extend(i.payment_terms.iter().map(|t| ("Zahlungsbedingungen".into(), t.clone())));

    View {
        title: format!("{kind} {}", i.number.as_deref().unwrap_or("ohne Nummer")),
        facts,
        parties,
        notes: i.notes.clone(),
        lines: i.lines.iter().map(|l| line(l, cur)).collect(),
        totals,
        taxes: i
            .taxes
            .iter()
            .map(|x| {
                let c = x.category.as_deref().unwrap_or("");
                let name = match codes::vat(c) {
                    "" => c.to_string(),
                    n => n.to_string(),
                };
                let m = |v: &Option<String>| v.as_deref().map_or(String::new(), |v| money(v, cur));
                let rate = x.rate.as_deref().map_or(String::new(), |r| format!("{} %", number(r, 0)));
                [name, rate, m(&x.base), m(&x.amount), x.exemption.clone().unwrap_or_default()]
            })
            .collect(),
        payment,
    }
}

pub fn size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} Byte"),
        1024..1_048_576 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{} MB", number(&format!("{:.1}", bytes as f64 / 1_048_576.0), 0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_format() {
        assert_eq!(number("1234567.5", 2), "1.234.567,50");
        assert_eq!(number("-999", 2), "-999,00");
        assert_eq!(number("0.12345", 2), "0,12345");
        assert_eq!(number("10.000", 0), "10");
        assert_eq!(number("abc", 2), "abc");
        assert_eq!(date("2024-11-05"), "05.11.2024");
        assert_eq!(date("morgen"), "morgen");
    }
}
