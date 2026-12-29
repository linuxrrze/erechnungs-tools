//! Klartext zu den häufigsten Codes. Unbekannte Codes werden unverändert angezeigt.

pub fn invoice_type(c: &str) -> &'static str {
    match c {
        "326" => "Teilrechnung",
        "380" => "Rechnung",
        "381" => "Gutschrift",
        "384" => "Korrekturrechnung",
        "386" => "Vorauszahlungsrechnung",
        "389" => "Gutschrift im Gutschriftverfahren (Selbstfakturierung)",
        "261" => "Gutschrift (Selbstfakturierung)",
        "751" => "Rechnungsinformation für Buchungszwecke",
        "875" => "Abschlagsrechnung (Bau)",
        "876" => "Teilschlussrechnung (Bau)",
        "877" => "Schlussrechnung (Bau)",
        _ => "Rechnung",
    }
}

pub fn payment(c: &str) -> &'static str {
    match c {
        "10" => "Barzahlung",
        "20" => "Scheck",
        "30" => "Überweisung",
        "42" => "Zahlung auf Bankkonto",
        "48" => "Kartenzahlung",
        "49" => "Lastschrift",
        "54" => "Kreditkarte",
        "55" => "Debitkarte",
        "57" => "Dauerauftrag",
        "58" => "SEPA-Überweisung",
        "59" => "SEPA-Lastschrift",
        "68" => "Online-Zahlungsdienst",
        "97" => "Verrechnung",
        "1" => "Nicht festgelegt",
        "ZZZ" => "Vereinbarte Zahlungsart",
        _ => "",
    }
}

pub fn vat(c: &str) -> &'static str {
    match c {
        "S" => "Umsatzsteuer",
        "Z" => "Nullsatz",
        "E" => "Steuerbefreit",
        "AE" => "Umkehrung der Steuerschuldnerschaft",
        "K" => "Innergemeinschaftliche Lieferung",
        "G" => "Ausfuhr, steuerfrei",
        "O" => "Nicht steuerbar",
        "L" => "IGIC (Kanaren)",
        "M" => "IPSI (Ceuta/Melilla)",
        _ => "",
    }
}

pub fn unit(c: &str) -> &str {
    match c {
        "H87" | "C62" | "EA" | "PCE" | "XPP" => "Stk.",
        "NAR" | "NPR" => "Anz.",
        "HUR" => "Std.",
        "MIN" => "Min.",
        "DAY" => "Tage",
        "WEE" => "Wochen",
        "MON" => "Monate",
        "ANN" => "Jahre",
        "KGM" => "kg",
        "GRM" => "g",
        "TNE" => "t",
        "MTR" => "m",
        "CMT" => "cm",
        "MMT" => "mm",
        "KMT" | "KTM" => "km",
        "MTK" => "m²",
        "MTQ" => "m³",
        "LTR" => "l",
        "KWH" => "kWh",
        "LS" => "pauschal",
        "SET" => "Set",
        "P1" => "%",
        "XPK" | "PK" => "Pkg.",
        "XCT" | "CT" => "Karton",
        "XBX" | "BX" => "Kiste",
        c => c,
    }
}
