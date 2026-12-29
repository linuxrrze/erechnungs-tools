//! Prüft elektronische Signaturen: PAdES/PKCS#7 in PDFs, XMLDSig/XAdES im XML und abgesetzte Signaturen.
//!
//! Festgestellt wird, ob der Inhalt seit dem Signieren unverändert ist und wen das Zertifikat nennt.
//! Ob dem Aussteller zu trauen ist (EU-Vertrauensliste, Sperrlisten), wird nicht geprüft.

use base64::Engine;
use cms::cert::CertificateChoices;
use cms::cert::x509::Certificate;
use cms::cert::x509::ext::pkix::SubjectKeyIdentifier;
use cms::content_info::ContentInfo;
use cms::signed_data::{SignedData, SignerIdentifier, SignerInfo};
use der::asn1::{ObjectIdentifier, OctetString};
use der::{Decode, Encode, Tag, Tagged};
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use rsa::pkcs8::DecodePublicKey;
use sha2::Digest;
use std::collections::BTreeMap;

type XNode<'a> = roxmltree::Node<'a, 'a>;

const DS: &str = "http://www.w3.org/2000/09/xmldsig#";

#[derive(Debug, Clone, PartialEq)]
pub enum Integrity {
    Intact,
    /// Inhalt oder Signatur wurden verändert
    Broken(String),
    /// Verfahren oder Aufbau nicht unterstützt
    Unknown(String),
}

#[derive(Debug)]
pub struct Signature {
    pub integrity: Integrity,
    pub signer: Option<Signer>,
    /// Vom Unterzeichner angegebener Zeitpunkt, `JJJJ-MM-TTThh:mm…`
    pub time: Option<String>,
    /// Grund, falls die Signatur nicht die ganze Rechnung schützt
    pub partial: Option<String>,
    /// Nach dem Signieren wurde die Datei ergänzt, die Rechnungsdaten sind aber dieselben.
    pub extended: bool,
    pub sha1: bool,
}

#[derive(Debug)]
pub struct Signer {
    pub name: String,
    pub issuer: String,
    pub self_signed: bool,
    pub not_before: String,
    pub not_after: String,
    /// Das Zertifikat bezeichnet sich als qualifiziert (nach eIDAS).
    pub qualified: bool,
}

/// Signaturfeld eines PDFs
#[derive(Clone, Debug)]
pub struct PdfSignature {
    pub sub_filter: String,
    pub byte_range: Vec<i64>,
    pub time: Option<String>,
}

enum Fail {
    Broken(String),
    Unknown(String),
}

type Res<T> = Result<T, Fail>;

fn broken<T>(s: impl Into<String>) -> Res<T> {
    Err(Fail::Broken(s.into()))
}

fn unknown<T>(s: impl Into<String>) -> Res<T> {
    Err(Fail::Unknown(s.into()))
}

impl Signature {
    fn new() -> Signature {
        Signature {
            integrity: Integrity::Intact,
            signer: None,
            time: None,
            partial: None,
            extended: false,
            sha1: false,
        }
    }

    fn finish(mut self, r: Res<()>) -> Signature {
        self.integrity = match r {
            Ok(()) => Integrity::Intact,
            Err(Fail::Broken(s)) => Integrity::Broken(s),
            Err(Fail::Unknown(s)) => Integrity::Unknown(s),
        };
        self
    }
}

// ---------------------------------------------------------------- Kryptografie

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn digest(self, parts: &[&[u8]]) -> Vec<u8> {
        fn run<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut d = D::new();
            parts.iter().for_each(|p| d.update(p));
            d.finalize().to_vec()
        }
        match self {
            Hash::Sha1 => run::<sha1::Sha1>(parts),
            Hash::Sha256 => run::<sha2::Sha256>(parts),
            Hash::Sha384 => run::<sha2::Sha384>(parts),
            Hash::Sha512 => run::<sha2::Sha512>(parts),
        }
    }

    fn from_oid(o: &ObjectIdentifier) -> Res<Hash> {
        Ok(match o.to_string().as_str() {
            "1.3.14.3.2.26" => Hash::Sha1,
            "2.16.840.1.101.3.4.2.1" => Hash::Sha256,
            "2.16.840.1.101.3.4.2.2" => Hash::Sha384,
            "2.16.840.1.101.3.4.2.3" => Hash::Sha512,
            x => return unknown(format!("Hashverfahren {x} wird nicht unterstützt")),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scheme {
    Rsa,
    RsaPss,
    Ecdsa,
}

/// `raw_ecdsa`: XML legt ECDSA-Werte als r‖s ab, CMS als DER.
fn verify(cert_key: &[u8], scheme: Scheme, hash: Hash, prehash: &[u8], sig: &[u8], raw_ecdsa: bool) -> Res<()> {
    let bad = || Fail::Broken("Der Signaturwert passt nicht zum Zertifikat und zu den signierten Daten".into());
    if scheme != Scheme::Ecdsa {
        let key = rsa::PublicKey::from_public_key_der(cert_key)
            .map_err(|_| Fail::Unknown("Der Schlüssel im Zertifikat ist kein lesbarer RSA-Schlüssel".into()))?;
        return rsa_verify(&key, scheme, hash, prehash, sig).map_err(|_| bad());
    }
    macro_rules! curve {
        ($m:path) => {{
            use $m as c;
            if let Ok(key) = c::VerifyingKey::from_public_key_der(cert_key) {
                let s = if raw_ecdsa { c::Signature::from_slice(sig) } else { c::Signature::from_der(sig) };
                return s.and_then(|s| key.verify_prehash(prehash, &s)).map_err(|_| bad());
            }
        }};
    }
    curve!(p256::ecdsa);
    curve!(p384::ecdsa);
    curve!(p521::ecdsa);
    macro_rules! brainpool {
        ($m:path) => {{
            use $m as c;
            if let Ok(key) = ecdsa::VerifyingKey::<c>::from_public_key_der(cert_key) {
                let s = if raw_ecdsa {
                    ecdsa::Signature::<c>::from_slice(sig)
                } else {
                    ecdsa::Signature::<c>::from_der(sig)
                };
                return s.and_then(|s| key.verify_prehash(prehash, &s)).map_err(|_| bad());
            }
        }};
    }
    brainpool!(bp256::BrainpoolP256r1);
    brainpool!(bp384::BrainpoolP384r1);
    unknown("Die elliptische Kurve des Schlüssels wird nicht unterstützt")
}

fn rsa_verify(key: &rsa::PublicKey, scheme: Scheme, h: Hash, prehash: &[u8], sig: &[u8]) -> rsa::Result<()> {
    macro_rules! by {
        ($d:ty) => {
            if scheme == Scheme::RsaPss {
                // Die Salt-Länge ist nicht vorgeschrieben und wird aus der Signatur ermittelt.
                let k = rsa::pss::VerifyingKey::<$d>::new_with_auto_salt_len(key.clone());
                rsa::pss::Signature::try_from(sig)
                    .and_then(|s| k.verify_prehash(prehash, &s))
                    .map_err(|_| rsa::Error::Verification)
            } else {
                key.pkcs1v15_verify_prehash::<$d>(prehash, sig)
            }
        };
    }
    match h {
        Hash::Sha1 => by!(sha1::Sha1),
        Hash::Sha256 => by!(sha2::Sha256),
        Hash::Sha384 => by!(sha2::Sha384),
        Hash::Sha512 => by!(sha2::Sha512),
    }
}

fn spki(c: &Certificate) -> Res<Vec<u8>> {
    c.tbs_certificate
        .subject_public_key_info
        .to_der()
        .map_err(|_| Fail::Unknown("Der Schlüssel im Zertifikat ist nicht lesbar".into()))
}

fn signer(c: &Certificate) -> Signer {
    let t = &c.tbs_certificate;
    let name = |n: &cms::cert::x509::name::Name| {
        let find = |oid: &str| {
            n.0.iter().flat_map(|r| r.0.iter()).find(|a| a.oid.to_string() == oid).map(|a| {
                let v = a.value.value();
                if a.value.tag() == Tag::BmpString {
                    let u: Vec<u16> = v.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
                    return String::from_utf16_lossy(&u);
                }
                String::from_utf8_lossy(v).into_owned()
            })
        };
        let (cn, o) = (find("2.5.4.3"), find("2.5.4.10"));
        match (cn, o) {
            (Some(c), Some(o)) if c != o => format!("{c} ({o})"),
            (Some(x), _) | (None, Some(x)) => x,
            _ => n.to_string(),
        }
    };
    let date = |t: &cms::cert::x509::time::Time| t.to_date_time().to_string();
    // qcStatements mit QcCompliance (0.4.0.1862.1.1)
    let qualified = t.extensions.iter().flatten().any(|e| {
        e.extn_id.to_string() == "1.3.6.1.5.5.7.1.3"
            && e.extn_value.as_bytes().windows(8).any(|w| w == [0x06, 0x06, 0x04, 0x00, 0x8E, 0x46, 0x01, 0x01])
    });
    Signer {
        name: name(&t.subject),
        issuer: name(&t.issuer),
        self_signed: t.subject == t.issuer,
        not_before: date(&t.validity.not_before),
        not_after: date(&t.validity.not_after),
        qualified,
    }
}

// ------------------------------------------------------------------------ CMS

/// Ein ASN.1-Element: Kennung, Inhalt und Unterelemente
struct Tlv<'a> {
    tag: u8,
    body: &'a [u8],
    children: Vec<Tlv<'a>>,
}

/// Liest ein Element in BER-Kodierung, auch mit unbestimmter Länge; liefert auch den Rest.
fn tlv(b: &[u8], depth: usize) -> Option<(Tlv<'_>, &[u8])> {
    let tag = *b.first()?;
    if depth > 40 || tag & 0x1F == 0x1F {
        return None;
    }
    let first = *b.get(1)? as usize;
    let n = if first < 0x80 { 0 } else { first & 0x7F };
    let start = 2 + n;
    let constructed = tag & 0x20 != 0;
    let mut children = vec![];
    if first == 0x80 {
        let mut rest = &b[2..];
        while !rest.starts_with(&[0, 0]) {
            let (c, r) = tlv(rest, depth + 1)?;
            children.push(c);
            rest = r;
        }
        return constructed.then_some((Tlv { tag, body: &[], children }, &rest[2..]));
    }
    if n > 4 {
        return None;
    }
    let len = if n == 0 { first } else { b.get(2..start)?.iter().fold(0usize, |a, x| a << 8 | *x as usize) };
    let end = start.checked_add(len)?;
    let body = b.get(start..end)?;
    if constructed {
        let mut rest = body;
        while !rest.is_empty() {
            let (c, r) = tlv(rest, depth + 1)?;
            children.push(c);
            rest = r;
        }
    }
    Some((Tlv { tag, body, children }, &b[end..]))
}

impl Tlv<'_> {
    /// Schreibt das Element in DER. `sort`: Mengen in die vorgeschriebene Reihenfolge bringen
    fn der(&self, sort: bool) -> Vec<u8> {
        let mut tag = self.tag;
        let body = if tag & 0x20 == 0 {
            self.body.to_vec()
        } else {
            let mut parts: Vec<Vec<u8>> = self.children.iter().map(|c| c.der(sort)).collect();
            if tag == 0x24 {
                // Zerstückelter OCTET STRING
                tag = 0x04;
                parts = self.children.iter().map(|c| c.octets()).collect();
            } else if sort && (tag == 0x31 || self.is_attribute_set()) {
                parts.sort();
            }
            parts.concat()
        };
        let mut out = vec![tag];
        match body.len() {
            l @ 0..0x80 => out.push(l as u8),
            l => {
                let bytes: Vec<u8> = l.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
                out.push(0x80 | bytes.len() as u8);
                out.extend(bytes);
            }
        }
        out.extend(body);
        out
    }

    fn octets(&self) -> Vec<u8> {
        if self.tag & 0x20 == 0 { self.body.to_vec() } else { self.children.iter().flat_map(|c| c.octets()).collect() }
    }

    /// Implizit gekennzeichnete Mengen: [0]/[1] mit Attributen (SEQUENCE aus OID und SET)
    fn is_attribute_set(&self) -> bool {
        matches!(self.tag, 0xA0 | 0xA1)
            && self.children.iter().all(|c| {
                c.tag == 0x30 && c.children.len() == 2 && c.children[0].tag == 0x06 && c.children[1].tag == 0x31
            })
    }

    /// Die signierten Attribute in der Reihenfolge, in der sie in der Datei stehen
    fn signed_attributes(&self) -> Option<Vec<u8>> {
        let signed_data = self.children.get(1)?.children.first()?;
        let info = signed_data.children.last()?.children.first()?;
        let mut d = info.children.iter().find(|c| c.tag == 0xA0)?.der(false);
        d[0] = 0x31;
        Some(d)
    }
}

fn attribute(si: &SignerInfo, oid: &str) -> Option<der::Any> {
    let a = si.signed_attrs.as_ref()?.iter().find(|a| a.oid.to_string() == oid)?;
    a.values.get(0).cloned()
}

/// Prüft eine CMS-Signatur über `content` (aneinandergehängt).
fn cms(bytes: &[u8], content: &[&[u8]], legacy_sha1: bool, out: &mut Signature) -> Res<()> {
    let unreadable = |_| Fail::Unknown("Die Signatur hat keinen lesbaren Aufbau (CMS)".into());
    // Hinter der Signatur folgen in PDFs Füllnullen; sie bleiben als Rest übrig.
    let Some((tree, _)) = tlv(bytes, 0) else { return unknown("Die Signatur hat keinen lesbaren Aufbau (CMS)") };
    let der = tree.der(true);
    let info = ContentInfo::from_der(&der).map_err(unreadable)?;
    let sd: SignedData = info.content.decode_as().map_err(unreadable)?;
    let certs: Vec<&Certificate> = sd
        .certificates
        .iter()
        .flat_map(|c| c.0.iter())
        .filter_map(|c| if let CertificateChoices::Certificate(c) = c { Some(c) } else { None })
        .collect();
    if sd.signer_infos.0.len() != 1 {
        return unknown(format!("Die Signatur nennt {} Unterzeichner statt einem", sd.signer_infos.0.len()));
    }
    let si = sd.signer_infos.0.get(0).expect("Länge geprüft");
    let cert = certs.iter().find(|c| match &si.sid {
        SignerIdentifier::IssuerAndSerialNumber(i) => {
            i.issuer == c.tbs_certificate.issuer && i.serial_number == c.tbs_certificate.serial_number
        }
        SignerIdentifier::SubjectKeyIdentifier(k) => c
            .tbs_certificate
            .get::<SubjectKeyIdentifier>()
            .is_ok_and(|x| x.is_some_and(|(_, x)| x.0 == k.0)),
    });
    let Some(cert) = cert else { return unknown("Das Zertifikat des Unterzeichners fehlt in der Signatur") };
    out.signer = Some(signer(cert));
    if let Some(t) = attribute(si, "1.2.840.113549.1.9.5")
        && let Ok(t) = t.to_der().and_then(|d| cms::cert::x509::time::Time::from_der(&d))
    {
        out.time = Some(t.to_date_time().to_string());
    }

    let digest = Hash::from_oid(&si.digest_alg.oid)?;
    let alg = si.signature_algorithm.oid.to_string();
    let (scheme, hash) = match alg.as_str() {
        "1.2.840.113549.1.1.1" => (Scheme::Rsa, digest),
        "1.2.840.113549.1.1.5" => (Scheme::Rsa, Hash::Sha1),
        "1.2.840.113549.1.1.11" => (Scheme::Rsa, Hash::Sha256),
        "1.2.840.113549.1.1.12" => (Scheme::Rsa, Hash::Sha384),
        "1.2.840.113549.1.1.13" => (Scheme::Rsa, Hash::Sha512),
        // Die Parameter nennen denselben Hash; andere Kombinationen scheitern an der Prüfung selbst.
        "1.2.840.113549.1.1.10" => (Scheme::RsaPss, digest),
        "1.2.840.10045.2.1" => (Scheme::Ecdsa, digest),
        "1.2.840.10045.4.1" => (Scheme::Ecdsa, Hash::Sha1),
        "1.2.840.10045.4.3.2" => (Scheme::Ecdsa, Hash::Sha256),
        "1.2.840.10045.4.3.3" => (Scheme::Ecdsa, Hash::Sha384),
        "1.2.840.10045.4.3.4" => (Scheme::Ecdsa, Hash::Sha512),
        x => return unknown(format!("Signaturverfahren {x} wird nicht unterstützt")),
    };
    out.sha1 = digest == Hash::Sha1 || hash == Hash::Sha1;

    // adbe.pkcs7.sha1 signiert den SHA-1-Wert des Dokuments, der in der Signatur liegt.
    let inner = sd.encap_content_info.econtent.as_ref().map(|c| c.value().to_vec());
    let sha1 = Hash::Sha1.digest(content);
    let content: Vec<&[u8]> = match (&inner, legacy_sha1) {
        (Some(i), true) => {
            out.sha1 = true;
            if *i != sha1 {
                return broken("Der Inhalt wurde nach dem Signieren verändert");
            }
            vec![i]
        }
        (Some(_), false) => return unknown("Die Signatur enthält eigene Daten, statt sich auf die Datei zu beziehen"),
        (None, _) => content.to_vec(),
    };
    let prehash = match &si.signed_attrs {
        Some(attrs) => {
            let Some(md) = attribute(si, "1.2.840.113549.1.9.4") else {
                return unknown("In der Signatur fehlt der Hashwert des Inhalts");
            };
            let md: OctetString = md.decode_as().map_err(unreadable)?;
            if md.as_bytes() != digest.digest(&content) {
                return broken("Der Inhalt wurde nach dem Signieren verändert");
            }
            // Manche Programme signieren die Attribute, ohne sie vorschriftsgemäß zu sortieren.
            if let Some(original) = tree.signed_attributes() {
                let h = hash.digest(&[&original]);
                if verify(&spki(cert)?, scheme, hash, &h, si.signature.as_bytes(), false).is_ok() {
                    return Ok(());
                }
            }
            hash.digest(&[&attrs.to_der().map_err(unreadable)?])
        }
        None => hash.digest(&content),
    };
    verify(&spki(cert)?, scheme, hash, &prehash, si.signature.as_bytes(), false)
}

/// Abgesetzte CMS-Signatur (`.p7s`) zu einer Datei
fn detached_cms(sig: &[u8], file: &[u8]) -> Signature {
    let mut out = Signature::new();
    let r = cms(sig, &[file], false, &mut out);
    out.finish(r)
}

// ------------------------------------------------------------------------ PDF

/// `same_invoice` prüft, ob der angegebene frühere Stand der Datei dieselben Rechnungsdaten enthält.
pub fn pdf(raw: &[u8], field: &PdfSignature, same_invoice: &dyn Fn(&[u8]) -> bool) -> Signature {
    let mut out = Signature::new();
    out.time = field.time.clone();
    let r = pdf_field(raw, field, same_invoice, &mut out);
    out.finish(r)
}

fn pdf_field(raw: &[u8], f: &PdfSignature, same: &dyn Fn(&[u8]) -> bool, out: &mut Signature) -> Res<()> {
    let r: Vec<usize> = f.byte_range.iter().filter_map(|x| usize::try_from(*x).ok()).collect();
    let [0, a, b, len] = r[..] else { return unknown("Die Angabe des signierten Bereichs ist ungewöhnlich") };
    let Some(end) = b.checked_add(len).filter(|e| a < b && *e <= raw.len()) else {
        return broken("Der signierte Bereich passt nicht zur Datei; sie ist gekürzt oder verändert");
    };
    // Ausgespart sein darf nur der Signaturwert selbst, sonst ließe sich dort Inhalt verstecken.
    let hex = raw[a..b].strip_prefix(b"<").and_then(|h| h.strip_suffix(b">"));
    let digits = hex.map(|h| h.iter().filter(|c| !c.is_ascii_whitespace()).map(|c| (*c as char).to_digit(16)));
    let Some(digits) = digits.and_then(|d| d.collect::<Option<Vec<u32>>>()) else {
        return broken("Außer der Signatur ist weiterer Inhalt vom Schutz ausgenommen");
    };
    let bytes: Vec<u8> = digits.chunks(2).map(|c| (c[0] << 4 | c.get(1).unwrap_or(&0)) as u8).collect();
    let legacy = match f.sub_filter.as_str() {
        "adbe.pkcs7.detached" | "ETSI.CAdES.detached" => false,
        "adbe.pkcs7.sha1" => true,
        x => return unknown(format!("Signaturformat „{x}“ wird nicht unterstützt")),
    };
    cms(&bytes, &[&raw[..a], &raw[b..end]], legacy, out)?;
    if raw[end..].iter().any(|c| !c.is_ascii_whitespace() && *c != 0) {
        if !same(&raw[..end]) {
            return broken("Die eingebetteten Rechnungsdaten wurden nach dem Signieren geändert oder ergänzt");
        }
        out.extended = true;
    }
    Ok(())
}

// ------------------------------------------------------------------------ XML

fn find<'a>(n: XNode<'a>, name: &str) -> Option<XNode<'a>> {
    n.children().find(|c| c.has_tag_name((DS, name)))
}

fn b64(n: XNode) -> Res<Vec<u8>> {
    let t: String = n.descendants().filter(|t| t.is_text()).filter_map(|t| t.text()).collect();
    let t: String = t.split_whitespace().collect();
    base64::engine::general_purpose::STANDARD
        .decode(t)
        .map_err(|_| Fail::Broken("Ein Wert der Signatur ist kein gültiges Base64".into()))
}

/// Alle Signaturen im Dokument, die nicht ihrerseits in einer Signatur stecken
pub fn xml(doc: &roxmltree::Document) -> Vec<Signature> {
    let inside = |n: &XNode| n.ancestors().skip(1).any(|a| a.has_tag_name((DS, "Signature")));
    doc.root()
        .descendants()
        .filter(|n| n.has_tag_name((DS, "Signature")) && !inside(n))
        .map(|n| xml_one(n, None))
        .collect()
}

/// Abgesetzte Signatur (`.p7s` oder XMLDSig) zur Datei `file`
pub fn detached(sig: &[u8], file: &[u8]) -> Result<Signature, String> {
    let text = String::from_utf8_lossy(sig);
    if text.trim_start_matches('\u{FEFF}').trim_start().starts_with('<') {
        let doc = roxmltree::Document::parse(text.trim_start_matches('\u{FEFF}')).map_err(|e| e.to_string())?;
        let n = doc.root().descendants().find(|n| n.has_tag_name((DS, "Signature")));
        return Ok(xml_one(n.ok_or("Die Signaturdatei enthält keine XML-Signatur")?, Some(file)));
    }
    // PEM oder reines Base64
    let body: String = text.lines().filter(|l| !l.starts_with("-----")).flat_map(str::split_whitespace).collect();
    let decoded = base64::engine::general_purpose::STANDARD.decode(body).ok().filter(|_| sig.first() != Some(&0x30));
    Ok(detached_cms(decoded.as_deref().unwrap_or(sig), file))
}

fn xml_one(sig: XNode, file: Option<&[u8]>) -> Signature {
    let mut out = Signature::new();
    let time = sig.descendants().find(|n| n.tag_name().name() == "SigningTime").and_then(|n| n.text());
    out.time = time.map(|t| t.trim().to_string());
    let r = xml_signature(sig, file, &mut out);
    out.finish(r)
}

fn hash_uri(u: &str) -> Res<Hash> {
    Ok(match u {
        "http://www.w3.org/2000/09/xmldsig#sha1" => Hash::Sha1,
        "http://www.w3.org/2001/04/xmlenc#sha256" => Hash::Sha256,
        "http://www.w3.org/2001/04/xmldsig-more#sha384" => Hash::Sha384,
        "http://www.w3.org/2001/04/xmlenc#sha512" => Hash::Sha512,
        _ => return unknown(format!("Hashverfahren {u} wird nicht unterstützt")),
    })
}

fn method_uri(u: &str) -> Res<(Scheme, Hash)> {
    let tail = u.rsplit('#').next().unwrap_or("");
    let hash = |s: &str| match s {
        "sha1" => Some(Hash::Sha1),
        "sha256" => Some(Hash::Sha256),
        "sha384" => Some(Hash::Sha384),
        "sha512" => Some(Hash::Sha512),
        _ => None,
    };
    let r = if let Some(h) = tail.strip_prefix("rsa-") {
        hash(h).map(|h| (Scheme::Rsa, h))
    } else if let Some(h) = tail.strip_prefix("ecdsa-") {
        hash(h).map(|h| (Scheme::Ecdsa, h))
    } else {
        tail.strip_suffix("-rsa-MGF1").and_then(hash).map(|h| (Scheme::RsaPss, h))
    };
    r.ok_or_else(|| Fail::Unknown(format!("Signaturverfahren {u} wird nicht unterstützt")))
}

fn xml_signature<'a>(sig: XNode<'a>, file: Option<&[u8]>, out: &mut Signature) -> Res<()> {
    let missing = |s: &str| Fail::Unknown(format!("In der XML-Signatur fehlt {s}"));
    let si = find(sig, "SignedInfo").ok_or_else(|| missing("SignedInfo"))?;
    let value = b64(find(sig, "SignatureValue").ok_or_else(|| missing("SignatureValue"))?)?;
    let alg = |n: XNode<'a>, name: &str| find(n, name).and_then(|m| m.attribute("Algorithm"));
    let (scheme, hash) = method_uri(alg(si, "SignatureMethod").ok_or_else(|| missing("SignatureMethod"))?)?;
    out.sha1 = hash == Hash::Sha1;

    // Zertifikat zuerst, damit auch bei gebrochener Signatur klar ist, wer unterschrieben haben soll
    let info = find(sig, "KeyInfo");
    let mut certs = vec![];
    for c in info.into_iter().flat_map(|i| i.descendants()).filter(|n| n.has_tag_name((DS, "X509Certificate"))) {
        certs.push(Certificate::from_der(&b64(c)?).map_err(|_| Fail::Unknown("Zertifikat nicht lesbar".into()))?);
    }

    let mut whole = false;
    let mut skipped: Vec<String> = vec![];
    let refs: Vec<_> = si.children().filter(|c| c.has_tag_name((DS, "Reference"))).collect();
    if refs.is_empty() {
        return Err(missing("Reference"));
    }
    for r in refs {
        let h = hash_uri(alg(r, "DigestMethod").ok_or_else(|| missing("DigestMethod"))?)?;
        out.sha1 |= h == Hash::Sha1;
        let want = b64(find(r, "DigestValue").ok_or_else(|| missing("DigestValue"))?)?;
        let uri = r.attribute("URI").unwrap_or("?");
        let invoice;
        let got = if uri.is_empty() || uri.starts_with('#') {
            let node = target(sig, uri)?;
            invoice = file.is_none() && node == sig.document().root_element();
            let (bytes, skip) = transform(sig, node, r)?;
            if invoice {
                skipped.extend(skip);
            }
            h.digest(&[&bytes])
        } else if let Some(f) = file {
            if find(r, "Transforms").is_some() {
                return unknown("Umformungen bei abgesetzten Signaturen werden nicht unterstützt");
            }
            invoice = true;
            h.digest(&[f])
        } else {
            return unknown(format!("Die Signatur bezieht sich auf eine andere Datei: {uri}"));
        };
        if got != want {
            return broken(if invoice {
                "Der Inhalt wurde nach dem Signieren verändert"
            } else {
                "Ein signierter Teil wurde nach dem Signieren verändert"
            });
        }
        whole |= invoice;
    }

    let method = alg(si, "CanonicalizationMethod").ok_or_else(|| missing("CanonicalizationMethod"))?;
    let prefixes = find(si, "CanonicalizationMethod").map(inclusive_prefixes).unwrap_or_default();
    let prehash = hash.digest(&[&C14n::new(method, prefixes)?.run(si, &[])]);
    if certs.is_empty() {
        let kv = info.and_then(|i| i.descendants().find(|n| n.has_tag_name((DS, "RSAKeyValue"))));
        let Some(kv) = kv.filter(|_| scheme != Scheme::Ecdsa) else {
            return unknown("Die Signatur enthält kein Zertifikat");
        };
        let num = |n: &str| Ok(rsa::BoxedUint::from_be_slice_vartime(&b64(find(kv, n).ok_or_else(|| missing(n))?)?));
        let key = rsa::PublicKey::new(num("Modulus")?, num("Exponent")?)
            .map_err(|_| Fail::Unknown("Der RSA-Schlüssel ist nicht verwendbar".into()))?;
        rsa_verify(&key, scheme, hash, &prehash, &value)
            .map_err(|_| Fail::Broken("Der Signaturwert passt nicht zu den signierten Daten".into()))?;
    } else {
        // Die Reihenfolge der Zertifikate ist nicht festgelegt.
        let mut result = Ok(());
        for c in &certs {
            result = verify(&spki(c)?, scheme, hash, &prehash, &value, true);
            if result.is_ok() {
                out.signer = Some(signer(c));
                break;
            }
        }
        if result.is_err() {
            out.signer = Some(signer(&certs[0]));
        }
        result?;
    }
    if !whole {
        out.partial = Some("Die Signatur bezieht sich nicht auf die ganze Rechnung".into());
    } else if !skipped.is_empty() {
        out.partial = Some(format!("Vom Schutz ausgenommen: {}", skipped.join(", ")));
    }
    Ok(())
}

fn target<'a>(sig: XNode<'a>, uri: &str) -> Res<XNode<'a>> {
    let doc = sig.document();
    if uri.is_empty() || uri == "#xpointer(/)" {
        return Ok(doc.root_element());
    }
    let id = uri[1..].trim_start_matches("xpointer(id('").trim_end_matches("'))");
    let hits: Vec<_> = doc
        .descendants()
        .filter(|n| n.attributes().any(|a| matches!(a.name(), "Id" | "ID" | "id") && a.value() == id))
        .collect();
    match hits[..] {
        [n] => Ok(n),
        [] => broken(format!("Der signierte Teil „{id}“ fehlt")),
        // Mehrdeutige Kennungen sind ein bekannter Angriff (Signature Wrapping).
        _ => broken(format!("Die Kennung „{id}“ kommt mehrfach vor")),
    }
}

fn inclusive_prefixes(n: XNode) -> Vec<String> {
    let list = n.children().find(|c| c.tag_name().name() == "InclusiveNamespaces").and_then(|c| c.attribute("PrefixList"));
    list.unwrap_or("").split_whitespace().map(|p| if p == "#default" { "" } else { p }.to_string()).collect()
}

/// Wendet die Umformungen einer Referenz an; liefert auch Teile, die ungeschützt bleiben.
fn transform<'a>(sig: XNode<'a>, node: XNode<'a>, reference: XNode<'a>) -> Res<(Vec<u8>, Vec<String>)> {
    let mut without: Vec<XNode> = vec![];
    let mut skipped = vec![];
    let mut c14n = C14n::default();
    let list = find(reference, "Transforms");
    for t in list.into_iter().flat_map(|l| l.children()).filter(|t| t.has_tag_name((DS, "Transform"))) {
        let alg = t.attribute("Algorithm").unwrap_or("");
        match alg {
            "http://www.w3.org/2000/09/xmldsig#enveloped-signature" => without.push(sig),
            "http://www.w3.org/TR/1999/REC-xpath-19991116" => {
                let x = find(t, "XPath");
                let expr: String = x.and_then(|x| x.text()).unwrap_or("").split_whitespace().collect();
                let ns = |p: &str| x.and_then(|x| x.lookup_namespace_uri(Some(p))).unwrap_or("").to_string();
                without.extend(xpath_filter(sig, &expr, &ns, &mut skipped)?);
            }
            _ => c14n = C14n::new(alg, inclusive_prefixes(t))?,
        }
    }
    // Kommentare gehören bei Verweisen innerhalb des Dokuments nie zum signierten Inhalt.
    c14n.comments = false;
    Ok((c14n.run(node, &without), skipped))
}

/// Erkennt die gebräuchlichen XPath-Filter, die Teile vom signierten Inhalt ausnehmen.
fn xpath_filter<'a>(
    sig: XNode<'a>,
    expr: &str,
    ns: &dyn Fn(&str) -> String,
    skipped: &mut Vec<String>,
) -> Res<Vec<XNode<'a>>> {
    let unsupported = || Fail::Unknown("Der XPath-Filter der Signatur wird nicht unterstützt".into());
    let name = |s: &str| {
        let (p, l) = s.split_once(':')?;
        l.chars().all(|c| c.is_alphanumeric()).then(|| (ns(p), l.to_string()))
    };
    // count(ancestor-or-self::X|here()/ancestor::X[1])>count(ancestor-or-self::X): das X, in dem die Signatur steckt
    if let Some(q) = expr.strip_prefix("count(ancestor-or-self::").and_then(|r| r.split('|').next()) {
        if expr != format!("count(ancestor-or-self::{q}|here()/ancestor::{q}[1])>count(ancestor-or-self::{q})") {
            return Err(unsupported());
        }
        let (u, l) = name(q).ok_or_else(unsupported)?;
        return Ok(sig.ancestors().find(|a| a.has_tag_name((u.as_str(), l.as_str()))).into_iter().collect());
    }
    // not(ancestor-or-self::X)
    let inner = expr.strip_prefix("not(").and_then(|r| r.strip_suffix(')')).ok_or_else(unsupported)?;
    let q = inner.trim_start_matches("//").strip_prefix("ancestor-or-self::").ok_or_else(unsupported)?;
    let (u, l) = name(q).ok_or_else(unsupported)?;
    if !matches!(l.as_str(), "Signature" | "UBLExtensions" | "UBLDocumentSignatures") {
        skipped.push(q.to_string());
    }
    Ok(sig.document().descendants().filter(|n| n.has_tag_name((u.as_str(), l.as_str()))).collect())
}

/// Kanonisches XML 1.0 und 1.1, wahlweise exklusiv
#[derive(Default)]
struct C14n {
    exclusive: bool,
    v11: bool,
    comments: bool,
    prefixes: Vec<String>,
}

impl C14n {
    fn new(alg: &str, prefixes: Vec<String>) -> Res<C14n> {
        let (base, comments) = match alg.strip_suffix("WithComments") {
            Some(b) => (b.trim_end_matches('#'), true),
            None => (alg.trim_end_matches('#'), false),
        };
        let (exclusive, v11) = match base {
            "http://www.w3.org/TR/2001/REC-xml-c14n-20010315" => (false, false),
            "http://www.w3.org/2006/12/xml-c14n11" => (false, true),
            "http://www.w3.org/2001/10/xml-exc-c14n" => (true, false),
            _ => return unknown(format!("Umformung {alg} wird nicht unterstützt")),
        };
        Ok(C14n { exclusive, v11, comments, prefixes })
    }

    fn run(&self, n: XNode, without: &[XNode]) -> Vec<u8> {
        let mut out = String::new();
        let root = n.document().root_element();
        // Am Dokument selbst gehören auch Verarbeitungsanweisungen neben dem Wurzelelement dazu.
        let siblings: Vec<XNode> = if n == root { n.document().root().children().collect() } else { vec![n] };
        let mut after = false;
        for s in siblings {
            if s == n {
                self.node(s, true, &BTreeMap::new(), without, &mut out);
                after = true;
                continue;
            }
            let mut t = String::new();
            self.node(s, false, &BTreeMap::new(), without, &mut t);
            if !t.is_empty() {
                out += &if after { format!("\n{t}") } else { format!("{t}\n") };
            }
        }
        out.into_bytes()
    }

    fn node<'a>(
        &self,
        n: XNode<'a>,
        apex: bool,
        rendered: &BTreeMap<&'a str, &'a str>,
        without: &[XNode],
        out: &mut String,
    ) {
        if n.is_text() {
            for c in n.text().unwrap_or("").chars() {
                match c {
                    '&' => *out += "&amp;",
                    '<' => *out += "&lt;",
                    '>' => *out += "&gt;",
                    '\r' => *out += "&#xD;",
                    c => out.push(c),
                }
            }
            return;
        }
        if let Some(pi) = n.pi() {
            *out += &format!("<?{}{}?>", pi.target, pi.value.map_or(String::new(), |v| format!(" {v}")));
            return;
        }
        if n.is_comment() {
            if self.comments {
                *out += &format!("<!--{}-->", n.text().unwrap_or(""));
            }
            return;
        }
        if !n.is_element() || without.contains(&n) {
            return;
        }
        let src = n.document().input_text();
        let start = &src[n.range().start + 1..];
        let qname = &start[..start.find(|c: char| c.is_whitespace() || c == '/' || c == '>').unwrap_or(0)];
        let prefix = |q: &'a str| q.split_once(':').map_or("", |x| x.0);
        let mut attrs: Vec<(&str, &str, &str, &str)> = n
            .attributes()
            .map(|a| (a.namespace().unwrap_or(""), a.name(), &src[a.range_qname()], a.value()))
            .collect();
        if apex && !self.exclusive {
            // xml:lang und Ähnliches gilt vom weggelassenen Elternteil her weiter.
            for a in n.ancestors().skip(1).flat_map(|p| p.attributes()) {
                let xml = a.namespace() == Some("http://www.w3.org/XML/1998/namespace");
                if xml && !(self.v11 && a.name() == "id") && !attrs.iter().any(|x| x.0 == a.namespace().unwrap_or("") && x.1 == a.name()) {
                    attrs.push((a.namespace().unwrap_or(""), a.name(), &src[a.range_qname()], a.value()));
                }
            }
        }
        attrs.sort();

        let scope: BTreeMap<&str, &str> =
            n.namespaces().map(|x| (x.name().unwrap_or(""), x.uri())).filter(|x| x.0 != "xml").collect();
        let used = |p: &str| {
            !self.exclusive
                || self.prefixes.iter().any(|x| x == p)
                || prefix(qname) == p
                || !p.is_empty() && attrs.iter().any(|a| prefix(a.2) == p)
        };
        let mut now = rendered.clone();
        *out += "<";
        *out += qname;
        let value = |v: &str, out: &mut String| {
            for c in v.chars() {
                match c {
                    '&' => *out += "&amp;",
                    '<' => *out += "&lt;",
                    '"' => *out += "&quot;",
                    '\t' => *out += "&#x9;",
                    '\n' => *out += "&#xA;",
                    '\r' => *out += "&#xD;",
                    c => out.push(c),
                }
            }
        };
        let default = scope.get("").copied().unwrap_or("");
        if used("") && now.get("").copied().unwrap_or("") != default {
            *out += " xmlns=\"";
            value(default, out);
            *out += "\"";
            now.insert("", default);
        }
        for (p, uri) in scope.iter().filter(|x| !x.0.is_empty() && used(x.0)) {
            if now.get(p) != Some(uri) {
                *out += &format!(" xmlns:{p}=\"");
                value(uri, out);
                *out += "\"";
                now.insert(p, uri);
            }
        }
        for (_, _, q, v) in &attrs {
            *out += &format!(" {q}=\"");
            value(v, out);
            *out += "\"";
        }
        *out += ">";
        for c in n.children() {
            self.node(c, false, &now, without, out);
        }
        *out += &format!("</{qname}>");
    }
}
