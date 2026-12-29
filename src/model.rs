//! Syntaxunabhängiges Rechnungsmodell nach EN 16931, gelesen aus UBL, CII und ZUGFeRD 1.0.
//! Werte bleiben als Originaltext erhalten; formatiert wird erst bei der Ausgabe.

use crate::input::Syntax;
use crate::xpath::XNode;
use crate::xsd::decode_base64;
use serde::Serialize;

type Txt = Option<String>;

#[derive(Default, Serialize)]
pub struct Invoice {
    pub guideline: Txt,
    pub process: Txt,
    pub number: Txt,
    pub type_code: Txt,
    pub issue_date: Txt,
    pub due_date: Txt,
    pub tax_point_date: Txt,
    pub delivery_date: Txt,
    pub period: Option<Period>,
    pub currency: Txt,
    pub tax_currency: Txt,
    pub buyer_reference: Txt,
    pub order_reference: Txt,
    pub sales_order_reference: Txt,
    pub contract_reference: Txt,
    pub project_reference: Txt,
    pub despatch_reference: Txt,
    pub receipt_reference: Txt,
    pub tender_reference: Txt,
    pub accounting_reference: Txt,
    pub preceding_invoices: Vec<Preceding>,
    pub notes: Vec<String>,
    pub seller: Party,
    pub buyer: Party,
    pub payee: Option<Party>,
    pub tax_representative: Option<Party>,
    pub ship_to: Option<Party>,
    pub payments: Vec<Payment>,
    pub payment_terms: Vec<String>,
    pub remittance: Txt,
    pub allowances: Vec<Allowance>,
    pub taxes: Vec<Tax>,
    pub totals: Totals,
    pub lines: Vec<Line>,
    pub attachments: Vec<Attachment>,
}

#[derive(Serialize)]
pub struct Period {
    pub start: Txt,
    pub end: Txt,
}

#[derive(Serialize)]
pub struct Preceding {
    pub number: String,
    pub date: Txt,
}

#[derive(Default, Serialize)]
pub struct Party {
    pub name: Txt,
    pub trading_name: Txt,
    pub ids: Vec<String>,
    pub registration: Txt,
    pub legal_info: Txt,
    pub vat_id: Txt,
    pub tax_number: Txt,
    pub address: Vec<String>,
    pub zip: Txt,
    pub city: Txt,
    pub region: Txt,
    pub country: Txt,
    pub contact: Txt,
    pub phone: Txt,
    pub email: Txt,
    pub endpoint: Txt,
}

#[derive(Default, Serialize)]
pub struct Payment {
    pub code: Txt,
    pub text: Txt,
    pub iban: Txt,
    pub account_name: Txt,
    pub bic: Txt,
    pub card: Txt,
    pub mandate: Txt,
    pub creditor_id: Txt,
    pub debited_iban: Txt,
}

#[derive(Serialize)]
pub struct Allowance {
    pub charge: bool,
    pub reason: Txt,
    pub percent: Txt,
    pub base: Txt,
    pub amount: Txt,
    pub tax_category: Txt,
    pub tax_rate: Txt,
}

#[derive(Serialize)]
pub struct Tax {
    pub category: Txt,
    pub rate: Txt,
    pub base: Txt,
    pub amount: Txt,
    pub exemption: Txt,
}

#[derive(Default, Serialize)]
pub struct Totals {
    pub lines: Txt,
    pub allowances: Txt,
    pub charges: Txt,
    pub net: Txt,
    pub tax: Txt,
    pub tax_in_tax_currency: Txt,
    pub gross: Txt,
    pub prepaid: Txt,
    pub rounding: Txt,
    pub due: Txt,
}

#[derive(Default, Serialize)]
pub struct Line {
    pub id: Txt,
    /// Tiefe bei Unterpositionen (XRechnung-Extension, Factur-X EXTENDED)
    pub level: usize,
    pub name: Txt,
    pub description: Txt,
    pub notes: Vec<String>,
    pub seller_id: Txt,
    pub buyer_id: Txt,
    pub standard_id: Txt,
    pub attributes: Vec<(String, String)>,
    pub period: Option<Period>,
    pub quantity: Txt,
    pub unit: Txt,
    pub price: Txt,
    pub gross_price: Txt,
    pub price_base: Txt,
    pub allowances: Vec<Allowance>,
    pub tax_category: Txt,
    pub tax_rate: Txt,
    pub net: Txt,
}

#[derive(Serialize)]
pub struct Attachment {
    pub id: Txt,
    pub description: Txt,
    pub filename: Txt,
    pub mime: Txt,
    pub url: Txt,
    pub size: Option<usize>,
    #[serde(skip)]
    pub data: Option<Vec<u8>>,
}

/// Alle Nachfahren entlang eines Pfads lokaler Namen; `|` trennt Alternativen.
fn all<'a>(n: XNode<'a>, path: &str) -> Vec<XNode<'a>> {
    path.split('/').fold(vec![n], |cur, seg| {
        cur.into_iter()
            .flat_map(|n| n.children().filter(|c| c.is_element() && seg.split('|').any(|s| s == c.tag_name().name())))
            .collect()
    })
}

fn one<'a>(n: XNode<'a>, path: &str) -> Option<XNode<'a>> {
    all(n, path).into_iter().next()
}

fn value(n: XNode) -> Txt {
    let s: String = n.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn txt(n: XNode, path: &str) -> Txt {
    all(n, path).into_iter().find_map(value)
}

fn texts(n: XNode, path: &str) -> Vec<String> {
    all(n, path).into_iter().filter_map(value).collect()
}

/// Kennung mit Schema, z. B. `4000001123452 (0088)`
fn ident(n: XNode, path: &str) -> Txt {
    let n = if path.is_empty() { n } else { one(n, path)? };
    let v = value(n)?;
    Some(match n.attribute("schemeID") {
        Some(s) => format!("{v} ({s})"),
        None => v,
    })
}

/// CII-Datum im Format 102 (JJJJMMTT) in ISO-Schreibweise; ZUGFeRD 1.0 kennt auch Monat und Woche.
fn cii_date(n: XNode, path: &str) -> Txt {
    let d = all(n, &format!("{path}/DateTimeString|DateString|DateTime|Date")).into_iter().next()?;
    let v = value(d)?;
    if v.len() == 6 && v.is_ascii() {
        match d.attribute("format") {
            Some("610") => return Some(format!("{}/{}", &v[4..], &v[..4])),
            Some("616") => return Some(format!("KW {}/{}", &v[4..], &v[..4])),
            _ => {}
        }
    }
    if v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()) {
        return Some(format!("{}-{}-{}", &v[..4], &v[4..6], &v[6..]));
    }
    Some(v)
}

fn period(start: Txt, end: Txt) -> Option<Period> {
    (start.is_some() || end.is_some()).then_some(Period { start, end })
}

pub fn read(root: XNode, syntax: Syntax) -> Invoice {
    match syntax {
        Syntax::UblInvoice | Syntax::UblCreditNote => ubl(root),
        Syntax::Cii | Syntax::Zugferd1 => cii(root),
    }
}

// ---------------------------------------------------------------- UBL

fn ubl_party(p: XNode) -> Party {
    let a = one(p, "PostalAddress");
    let at = |path: &str| a.and_then(|a| txt(a, path));
    let schemes = all(p, "PartyTaxScheme");
    let tax_id = |vat: bool| {
        schemes
            .iter()
            .find(|s| txt(**s, "TaxScheme/ID").is_some_and(|i| i.eq_ignore_ascii_case("VAT")) == vat)
            .and_then(|s| txt(*s, "CompanyID"))
    };
    let trading = txt(p, "PartyName/Name");
    let legal = txt(p, "PartyLegalEntity/RegistrationName");
    Party {
        name: legal.clone().or(trading.clone()),
        trading_name: legal.and(trading),
        // Schema SEPA kennzeichnet die Gläubiger-ID; sie steht bei der Zahlung.
        ids: all(p, "PartyIdentification/ID")
            .into_iter()
            .filter(|n| n.attribute("schemeID") != Some("SEPA"))
            .filter_map(|n| ident(n, ""))
            .collect(),
        registration: ident(p, "PartyLegalEntity/CompanyID"),
        legal_info: txt(p, "PartyLegalEntity/CompanyLegalForm"),
        vat_id: tax_id(true),
        tax_number: tax_id(false),
        address: [at("StreetName"), at("AdditionalStreetName"), at("AddressLine/Line")].into_iter().flatten().collect(),
        zip: at("PostalZone"),
        city: at("CityName"),
        region: at("CountrySubentity"),
        country: at("Country/IdentificationCode"),
        contact: txt(p, "Contact/Name"),
        phone: txt(p, "Contact/Telephone"),
        email: txt(p, "Contact/ElectronicMail"),
        endpoint: ident(p, "EndpointID"),
    }
}

fn ubl_allowance(a: XNode) -> Allowance {
    Allowance {
        charge: txt(a, "ChargeIndicator").is_some_and(|c| c == "true" || c == "1"),
        reason: txt(a, "AllowanceChargeReason").or(txt(a, "AllowanceChargeReasonCode")),
        percent: txt(a, "MultiplierFactorNumeric"),
        base: txt(a, "BaseAmount"),
        amount: txt(a, "Amount"),
        tax_category: txt(a, "TaxCategory/ID"),
        tax_rate: txt(a, "TaxCategory/Percent"),
    }
}

fn ubl_line(l: XNode, level: usize, out: &mut Vec<Line>) {
    let party_period = one(l, "InvoicePeriod").and_then(|p| period(txt(p, "StartDate"), txt(p, "EndDate")));
    let qty = one(l, "InvoicedQuantity|CreditedQuantity");
    out.push(Line {
        id: txt(l, "ID"),
        level,
        name: txt(l, "Item/Name"),
        description: txt(l, "Item/Description"),
        notes: texts(l, "Note"),
        seller_id: txt(l, "Item/SellersItemIdentification/ID"),
        buyer_id: txt(l, "Item/BuyersItemIdentification/ID"),
        standard_id: ident(l, "Item/StandardItemIdentification/ID"),
        attributes: all(l, "Item/AdditionalItemProperty")
            .into_iter()
            .filter_map(|p| Some((txt(p, "Name")?, txt(p, "Value").unwrap_or_default())))
            .collect(),
        period: party_period,
        quantity: qty.and_then(value),
        unit: qty.and_then(|q| q.attribute("unitCode")).map(String::from),
        price: txt(l, "Price/PriceAmount"),
        gross_price: txt(l, "Price/AllowanceCharge/BaseAmount"),
        price_base: txt(l, "Price/BaseQuantity"),
        allowances: all(l, "AllowanceCharge").into_iter().map(ubl_allowance).collect(),
        tax_category: txt(l, "Item/ClassifiedTaxCategory/ID"),
        tax_rate: txt(l, "Item/ClassifiedTaxCategory/Percent"),
        net: txt(l, "LineExtensionAmount"),
    });
    for s in all(l, "SubInvoiceLine|SubCreditNoteLine") {
        ubl_line(s, level + 1, out);
    }
}

/// UBL stellt den Betreffcode (BT-21) der Bemerkung als `#ADU#` voran.
fn without_subject_code(n: &str) -> String {
    match n.strip_prefix('#').and_then(|r| r.split_once('#')) {
        Some((code, rest)) if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) => rest.trim().into(),
        _ => n.to_string(),
    }
}

fn ubl(r: XNode) -> Invoice {
    let currency = txt(r, "DocumentCurrencyCode");
    let tax_currency = txt(r, "TaxCurrencyCode");
    // Der Steuerbetrag kann zusätzlich in der Abrechnungswährung für die Umsatzsteuer vorkommen.
    let taxes = all(r, "TaxTotal/TaxAmount");
    let tax_in = |c: &Txt| {
        c.as_ref().and_then(|c| taxes.iter().find(|t| t.attribute("currencyID") == Some(c)).and_then(|t| value(*t)))
    };
    let mut lines = vec![];
    for l in all(r, "InvoiceLine|CreditNoteLine") {
        ubl_line(l, 0, &mut lines);
    }
    let total = |n: &str| txt(r, &format!("LegalMonetaryTotal/{n}"));
    let sepa = all(r, "AccountingSupplierParty/Party/PartyIdentification/ID")
        .into_iter()
        .chain(all(r, "PayeeParty/PartyIdentification/ID"))
        .find(|n| n.attribute("schemeID") == Some("SEPA"))
        .and_then(value);
    let refs = all(r, "AdditionalDocumentReference");
    let is_object = |n: &XNode| txt(*n, "DocumentTypeCode").as_deref() == Some("130");
    Invoice {
        guideline: txt(r, "CustomizationID"),
        process: txt(r, "ProfileID"),
        number: txt(r, "ID"),
        type_code: txt(r, "InvoiceTypeCode|CreditNoteTypeCode"),
        issue_date: txt(r, "IssueDate"),
        due_date: txt(r, "DueDate").or(txt(r, "PaymentMeans/PaymentDueDate")),
        tax_point_date: txt(r, "TaxPointDate"),
        delivery_date: txt(r, "Delivery/ActualDeliveryDate"),
        period: one(r, "InvoicePeriod").and_then(|p| period(txt(p, "StartDate"), txt(p, "EndDate"))),
        buyer_reference: txt(r, "BuyerReference"),
        order_reference: txt(r, "OrderReference/ID"),
        sales_order_reference: txt(r, "OrderReference/SalesOrderID"),
        contract_reference: txt(r, "ContractDocumentReference/ID"),
        project_reference: txt(r, "ProjectReference/ID").or_else(|| {
            refs.iter().find(|n| txt(**n, "DocumentTypeCode").as_deref() == Some("50")).and_then(|n| txt(*n, "ID"))
        }),
        despatch_reference: txt(r, "DespatchDocumentReference/ID"),
        receipt_reference: txt(r, "ReceiptDocumentReference/ID"),
        tender_reference: txt(r, "OriginatorDocumentReference/ID"),
        accounting_reference: txt(r, "AccountingCost"),
        preceding_invoices: all(r, "BillingReference/InvoiceDocumentReference")
            .into_iter()
            .filter_map(|n| Some(Preceding { number: txt(n, "ID")?, date: txt(n, "IssueDate") }))
            .collect(),
        notes: texts(r, "Note").iter().map(|n| without_subject_code(n)).collect(),
        seller: one(r, "AccountingSupplierParty/Party").map(ubl_party).unwrap_or_default(),
        buyer: one(r, "AccountingCustomerParty/Party").map(ubl_party).unwrap_or_default(),
        payee: one(r, "PayeeParty").map(ubl_party),
        tax_representative: one(r, "TaxRepresentativeParty").map(ubl_party),
        ship_to: one(r, "Delivery").and_then(|d| {
            let a = one(d, "DeliveryLocation/Address");
            let name = txt(d, "DeliveryParty/PartyName/Name");
            if a.is_none() && name.is_none() {
                return None;
            }
            let at = |p: &str| a.and_then(|a| txt(a, p));
            Some(Party {
                name,
                ids: ident(d, "DeliveryLocation/ID").into_iter().collect(),
                address: [at("StreetName"), at("AdditionalStreetName"), at("AddressLine/Line")]
                    .into_iter()
                    .flatten()
                    .collect(),
                zip: at("PostalZone"),
                city: at("CityName"),
                region: at("CountrySubentity"),
                country: at("Country/IdentificationCode"),
                ..Default::default()
            })
        }),
        payments: all(r, "PaymentMeans")
            .into_iter()
            .map(|p| Payment {
                code: txt(p, "PaymentMeansCode"),
                text: one(p, "PaymentMeansCode").and_then(|c| c.attribute("name")).map(String::from),
                iban: txt(p, "PayeeFinancialAccount/ID"),
                account_name: txt(p, "PayeeFinancialAccount/Name"),
                bic: txt(p, "PayeeFinancialAccount/FinancialInstitutionBranch/ID"),
                card: txt(p, "CardAccount/PrimaryAccountNumberID"),
                mandate: txt(p, "PaymentMandate/ID"),
                creditor_id: one(p, "PaymentMandate").and(sepa.clone()),
                debited_iban: txt(p, "PaymentMandate/PayerFinancialAccount/ID"),
            })
            .collect(),
        payment_terms: texts(r, "PaymentTerms/Note"),
        remittance: txt(r, "PaymentMeans/PaymentID"),
        allowances: all(r, "AllowanceCharge").into_iter().map(ubl_allowance).collect(),
        taxes: all(r, "TaxTotal/TaxSubtotal")
            .into_iter()
            .map(|t| Tax {
                category: txt(t, "TaxCategory/ID"),
                rate: txt(t, "TaxCategory/Percent"),
                base: txt(t, "TaxableAmount"),
                amount: txt(t, "TaxAmount"),
                exemption: txt(t, "TaxCategory/TaxExemptionReason").or(txt(t, "TaxCategory/TaxExemptionReasonCode")),
            })
            .collect(),
        totals: Totals {
            lines: total("LineExtensionAmount"),
            allowances: total("AllowanceTotalAmount"),
            charges: total("ChargeTotalAmount"),
            net: total("TaxExclusiveAmount"),
            tax: tax_in(&currency).or_else(|| taxes.first().and_then(|t| value(*t))),
            tax_in_tax_currency: if tax_currency != currency { tax_in(&tax_currency) } else { None },
            gross: total("TaxInclusiveAmount"),
            prepaid: total("PrepaidAmount"),
            rounding: total("PayableRoundingAmount"),
            due: total("PayableAmount"),
        },
        lines,
        attachments: refs
            .iter()
            .filter(|n| !is_object(n) && one(**n, "Attachment").is_some())
            .map(|n| {
                let b = one(*n, "Attachment/EmbeddedDocumentBinaryObject");
                attachment(
                    txt(*n, "ID"),
                    txt(*n, "DocumentDescription"),
                    b,
                    txt(*n, "Attachment/ExternalReference/URI"),
                )
            })
            .collect(),
        currency,
        tax_currency,
    }
}

fn attachment(id: Txt, description: Txt, b: Option<XNode>, url: Txt) -> Attachment {
    let data = b.and_then(value).and_then(|v| decode_base64(&v));
    Attachment {
        id,
        description,
        filename: b.and_then(|b| b.attribute("filename")).map(String::from),
        mime: b.and_then(|b| b.attribute("mimeCode")).map(String::from),
        url,
        size: data.as_ref().map(Vec::len),
        data,
    }
}

// ---------------------------------------------------------------- CII und ZUGFeRD 1.0

fn cii_party(p: XNode) -> Party {
    let a = one(p, "PostalTradeAddress");
    let at = |path: &str| a.and_then(|a| txt(a, path));
    let reg = |s: &str| {
        all(p, "SpecifiedTaxRegistration/ID").into_iter().find(|n| n.attribute("schemeID") == Some(s)).and_then(value)
    };
    let name = txt(p, "Name");
    Party {
        name: name.clone().or(txt(p, "SpecifiedLegalOrganization/TradingBusinessName")),
        trading_name: name.and(txt(p, "SpecifiedLegalOrganization/TradingBusinessName")),
        ids: all(p, "ID|GlobalID")
            .into_iter()
            .filter_map(|n| {
                let v = value(n)?;
                Some(n.attribute("schemeID").map_or(v.clone(), |s| format!("{v} ({s})")))
            })
            .collect(),
        registration: ident(p, "SpecifiedLegalOrganization/ID"),
        legal_info: txt(p, "Description"),
        vat_id: reg("VA"),
        tax_number: reg("FC"),
        address: [at("LineOne"), at("LineTwo"), at("LineThree")].into_iter().flatten().collect(),
        zip: at("PostcodeCode"),
        city: at("CityName"),
        region: at("CountrySubDivisionName"),
        country: at("CountryID"),
        contact: txt(p, "DefinedTradeContact/PersonName").or(txt(p, "DefinedTradeContact/DepartmentName")),
        phone: txt(p, "DefinedTradeContact/TelephoneUniversalCommunication/CompleteNumber"),
        email: txt(p, "DefinedTradeContact/EmailURIUniversalCommunication/URIID"),
        endpoint: ident(p, "URIUniversalCommunication/URIID"),
    }
}

fn cii_allowance(a: XNode) -> Allowance {
    Allowance {
        charge: txt(a, "ChargeIndicator/Indicator").is_some_and(|c| c == "true" || c == "1"),
        reason: txt(a, "Reason").or(txt(a, "ReasonCode")),
        percent: txt(a, "CalculationPercent"),
        base: txt(a, "BasisAmount"),
        amount: txt(a, "ActualAmount"),
        tax_category: txt(a, "CategoryTradeTax/CategoryCode"),
        tax_rate: txt(a, "CategoryTradeTax/RateApplicablePercent|ApplicablePercent"),
    }
}

fn cii(r: XNode) -> Invoice {
    let empty = r; // Fehlt eine Gruppe, liefern die Pfade unterhalb der Wurzel nichts.
    let doc = one(r, "ExchangedDocument|HeaderExchangedDocument").unwrap_or(empty);
    let ctx = one(r, "ExchangedDocumentContext|SpecifiedExchangedDocumentContext").unwrap_or(empty);
    let tx = one(r, "SupplyChainTradeTransaction|SpecifiedSupplyChainTradeTransaction").unwrap_or(empty);
    let agr = one(tx, "ApplicableHeaderTradeAgreement|ApplicableSupplyChainTradeAgreement").unwrap_or(empty);
    let del = one(tx, "ApplicableHeaderTradeDelivery|ApplicableSupplyChainTradeDelivery").unwrap_or(empty);
    let set = one(tx, "ApplicableHeaderTradeSettlement|ApplicableSupplyChainTradeSettlement").unwrap_or(empty);
    let currency = txt(set, "InvoiceCurrencyCode");
    let tax_currency = txt(set, "TaxCurrencyCode");
    let sum = one(
        set,
        "SpecifiedTradeSettlementHeaderMonetarySummation|SpecifiedTradeSettlementMonetarySummation",
    );
    let total = |n: &str| sum.and_then(|s| txt(s, n));
    let taxes = sum.map(|s| all(s, "TaxTotalAmount")).unwrap_or_default();
    let tax_in = |c: &Txt| {
        c.as_ref().and_then(|c| taxes.iter().find(|t| t.attribute("currencyID") == Some(c)).and_then(|t| value(*t)))
    };
    let refs = all(agr, "AdditionalReferencedDocument");
    let of_type = |c: &'static str| refs.iter().filter(move |n| txt(**n, "TypeCode").as_deref() == Some(c)).copied();
    let assigned = "IssuerAssignedID|ID";

    let mut lines: Vec<Line> = vec![];
    for l in all(tx, "IncludedSupplyChainTradeLineItem") {
        let ld = one(l, "AssociatedDocumentLineDocument").unwrap_or(empty);
        let la = one(l, "SpecifiedLineTradeAgreement|SpecifiedSupplyChainTradeAgreement").unwrap_or(empty);
        let ls = one(l, "SpecifiedLineTradeSettlement|SpecifiedSupplyChainTradeSettlement").unwrap_or(empty);
        let p = one(l, "SpecifiedTradeProduct").unwrap_or(empty);
        let qty = one(
            l,
            "SpecifiedLineTradeDelivery|SpecifiedSupplyChainTradeDelivery/BilledQuantity",
        );
        let parent = txt(ld, "ParentLineID");
        let level = parent.and_then(|p| lines.iter().find(|x| x.id.as_ref() == Some(&p))).map_or(0, |x| x.level + 1);
        lines.push(Line {
            id: txt(ld, "LineID"),
            level,
            name: txt(p, "Name"),
            description: txt(p, "Description"),
            notes: texts(ld, "IncludedNote/Content"),
            seller_id: txt(p, "SellerAssignedID"),
            buyer_id: txt(p, "BuyerAssignedID"),
            standard_id: ident(p, "GlobalID"),
            attributes: all(p, "ApplicableProductCharacteristic")
                .into_iter()
                .filter_map(|c| Some((txt(c, "Description")?, txt(c, "Value|ValueMeasure").unwrap_or_default())))
                .collect(),
            period: one(ls, "BillingSpecifiedPeriod")
                .and_then(|p| period(cii_date(p, "StartDateTime"), cii_date(p, "EndDateTime"))),
            quantity: qty.and_then(value),
            unit: qty.and_then(|q| q.attribute("unitCode")).map(String::from),
            price: txt(la, "NetPriceProductTradePrice/ChargeAmount"),
            gross_price: txt(la, "GrossPriceProductTradePrice/ChargeAmount"),
            price_base: txt(la, "NetPriceProductTradePrice/BasisQuantity"),
            allowances: all(ls, "SpecifiedTradeAllowanceCharge").into_iter().map(cii_allowance).collect(),
            tax_category: txt(ls, "ApplicableTradeTax/CategoryCode"),
            tax_rate: txt(ls, "ApplicableTradeTax/RateApplicablePercent|ApplicablePercent"),
            net: txt(
                ls,
                "SpecifiedTradeSettlementLineMonetarySummation|SpecifiedTradeSettlementMonetarySummation/LineTotalAmount",
            ),
        });
    }
    let terms = all(set, "SpecifiedTradePaymentTerms");
    let creditor = txt(set, "CreditorReferenceID");
    let mandate = txt(set, "SpecifiedTradePaymentTerms/DirectDebitMandateID");
    Invoice {
        guideline: txt(ctx, "GuidelineSpecifiedDocumentContextParameter/ID"),
        process: txt(ctx, "BusinessProcessSpecifiedDocumentContextParameter/ID"),
        number: txt(doc, "ID"),
        type_code: txt(doc, "TypeCode"),
        issue_date: cii_date(doc, "IssueDateTime"),
        due_date: terms.iter().find_map(|t| cii_date(*t, "DueDateDateTime")),
        tax_point_date: cii_date(set, "ApplicableTradeTax/TaxPointDate"),
        delivery_date: cii_date(del, "ActualDeliverySupplyChainEvent/OccurrenceDateTime"),
        period: one(set, "BillingSpecifiedPeriod")
            .and_then(|p| period(cii_date(p, "StartDateTime"), cii_date(p, "EndDateTime"))),
        buyer_reference: txt(agr, "BuyerReference"),
        order_reference: txt(agr, &format!("BuyerOrderReferencedDocument/{assigned}")),
        sales_order_reference: txt(agr, &format!("SellerOrderReferencedDocument/{assigned}")),
        contract_reference: txt(agr, &format!("ContractReferencedDocument/{assigned}")),
        project_reference: txt(agr, "SpecifiedProcuringProject/ID"),
        despatch_reference: txt(
            del,
            &format!("DespatchAdviceReferencedDocument|DeliveryNoteReferencedDocument/{assigned}"),
        ),
        receipt_reference: txt(del, &format!("ReceivingAdviceReferencedDocument/{assigned}")),
        tender_reference: of_type("50").find_map(|n| txt(n, assigned)),
        accounting_reference: txt(set, "ReceivableSpecifiedTradeAccountingAccount/ID"),
        preceding_invoices: all(set, "InvoiceReferencedDocument")
            .into_iter()
            .filter_map(|n| {
                Some(Preceding { number: txt(n, assigned)?, date: cii_date(n, "FormattedIssueDateTime|IssueDateTime") })
            })
            .collect(),
        notes: texts(doc, "IncludedNote/Content"),
        seller: one(agr, "SellerTradeParty").map(cii_party).unwrap_or_default(),
        buyer: one(agr, "BuyerTradeParty").map(cii_party).unwrap_or_default(),
        payee: one(set, "PayeeTradeParty").map(cii_party),
        tax_representative: one(agr, "SellerTaxRepresentativeTradeParty").map(cii_party),
        ship_to: one(del, "ShipToTradeParty").map(cii_party),
        payments: all(set, "SpecifiedTradeSettlementPaymentMeans")
            .into_iter()
            .map(|p| Payment {
                code: txt(p, "TypeCode"),
                text: txt(p, "Information"),
                iban: txt(p, "PayeePartyCreditorFinancialAccount/IBANID|ProprietaryID"),
                account_name: txt(p, "PayeePartyCreditorFinancialAccount/AccountName"),
                bic: txt(p, "PayeeSpecifiedCreditorFinancialInstitution/BICID"),
                card: txt(p, "ApplicableTradeSettlementFinancialCard/ID"),
                mandate: mandate.clone(),
                creditor_id: creditor.clone(),
                debited_iban: txt(p, "PayerPartyDebtorFinancialAccount/IBANID"),
            })
            .collect(),
        payment_terms: terms.iter().flat_map(|t| texts(*t, "Description")).collect(),
        remittance: txt(set, "PaymentReference"),
        allowances: all(set, "SpecifiedTradeAllowanceCharge").into_iter().map(cii_allowance).collect(),
        taxes: all(set, "ApplicableTradeTax")
            .into_iter()
            .map(|t| Tax {
                category: txt(t, "CategoryCode"),
                rate: txt(t, "RateApplicablePercent|ApplicablePercent"),
                base: txt(t, "BasisAmount"),
                amount: txt(t, "CalculatedAmount"),
                exemption: txt(t, "ExemptionReason").or(txt(t, "ExemptionReasonCode")),
            })
            .collect(),
        totals: Totals {
            lines: total("LineTotalAmount"),
            allowances: total("AllowanceTotalAmount"),
            charges: total("ChargeTotalAmount"),
            net: total("TaxBasisTotalAmount"),
            tax: tax_in(&currency).or_else(|| taxes.first().and_then(|t| value(*t))),
            tax_in_tax_currency: if tax_currency != currency { tax_in(&tax_currency) } else { None },
            gross: total("GrandTotalAmount"),
            prepaid: total("TotalPrepaidAmount"),
            rounding: total("RoundingAmount"),
            due: total("DuePayableAmount"),
        },
        lines,
        attachments: of_type("916")
            .map(|n| {
                attachment(txt(n, assigned), txt(n, "Name"), one(n, "AttachmentBinaryObject"), txt(n, "URIID"))
            })
            .collect(),
        currency,
        tax_currency,
    }
}
