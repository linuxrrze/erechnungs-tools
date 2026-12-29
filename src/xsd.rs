//! XML-Schema-Prüfung für die Sprachmittel, die UBL 2.1, UN/CEFACT CII und Factur-X verwenden:
//! sequence/choice/any, simpleContent, Attribute, Aufzählungen und eingebaute Datentypen.

use crate::schematron::location;
use crate::xpath::{Node, Res, XNode, parse_date, parse_decimal};
use base64::Engine;
use bigdecimal::BigDecimal;
use regex::Regex;
use std::collections::HashMap;

const XS: &str = "http://www.w3.org/2001/XMLSchema";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

type Name = (String, String);

#[derive(Default)]
pub struct Schema {
    elements: HashMap<Name, TypeRef>,
    types: HashMap<Name, Type>,
}

#[derive(Clone)]
enum TypeRef {
    Named(Name),
    Inline(Box<Type>),
}

#[derive(Clone)]
enum Type {
    Simple(Simple),
    Complex { content: Content, attrs: Vec<Attr> },
}

#[derive(Clone, Default)]
struct Simple {
    base: Option<Name>,
    enums: Vec<String>,
    patterns: Vec<Regex>,
    min_len: Option<usize>,
    max_len: Option<usize>,
    fraction: Option<usize>,
}

#[derive(Clone)]
enum Content {
    /// Text; Name eines einfachen oder komplexen Basistyps
    Text(Name),
    Elements(Particle),
    /// complexContent/extension: Basistyp und Zusatz
    Extends(Name, Particle),
}

#[derive(Clone)]
struct Attr {
    name: String,
    ty: Option<Name>,
    required: bool,
}

#[derive(Clone)]
struct Particle {
    min: usize,
    max: usize,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Element(Name, TypeRef),
    /// Verweis auf ein globales Element
    Ref(Name),
    Sequence(Vec<Particle>),
    Choice(Vec<Particle>),
    Any,
}

pub struct Violation {
    pub location: String,
    pub text: String,
}

fn qname(n: &XNode, s: &str) -> Name {
    let (p, l) = s.split_once(':').map_or((None, s), |(p, l)| (Some(p), l));
    (n.lookup_namespace_uri(p).unwrap_or("").to_string(), l.to_string())
}

fn kids<'a>(n: XNode<'a>) -> impl Iterator<Item = XNode<'a>> {
    n.children().filter(|c| c.is_element() && c.tag_name().namespace() == Some(XS))
}

impl Schema {
    pub fn load<'s>(files: impl Iterator<Item = &'s str>) -> Res<Schema> {
        let mut s = Schema::default();
        for f in files {
            let doc = roxmltree::Document::parse(f).map_err(|e| e.to_string())?;
            let root = doc.root_element();
            let tns = root.attribute("targetNamespace").unwrap_or("").to_string();
            let qualified = root.attribute("elementFormDefault") == Some("qualified");
            let p = Loader { tns, qualified };
            for n in kids(root) {
                let Some(name) = n.attribute("name") else { continue };
                let name = (p.tns.clone(), name.to_string());
                match n.tag_name().name() {
                    "element" => {
                        s.elements.insert(name, p.element_type(&n)?);
                    }
                    "complexType" | "simpleType" => {
                        s.types.insert(name, p.type_(&n)?);
                    }
                    _ => {}
                }
            }
        }
        Ok(s)
    }

    pub fn validate(&self, root: XNode) -> Vec<Violation> {
        let mut out = vec![];
        let key = name_of(&root);
        match self.elements.get(&key) {
            Some(t) => self.element(root, t, &mut out),
            None => add(&mut out, &root, format!("Unbekanntes Wurzelelement {}", key.1)),
        }
        out
    }

    /// Findet Elemente, deren Kinder nur in der falschen Reihenfolge stehen, und liefert je Element die richtige.
    pub fn reorder<'a>(&self, root: XNode<'a>) -> Vec<(XNode<'a>, Vec<XNode<'a>>)> {
        let mut out = vec![];
        if let Some(t) = self.elements.get(&name_of(&root)) {
            self.reorder_in(root, t, &mut out);
        }
        out
    }

    fn reorder_in<'a>(&self, n: XNode<'a>, t: &TypeRef, out: &mut Vec<(XNode<'a>, Vec<XNode<'a>>)>) {
        let Some(Type::Complex { content, .. }) = self.resolve(t) else { return };
        let parts: Vec<&Particle> = match content {
            Content::Text(_) => return,
            Content::Elements(p) => vec![p],
            Content::Extends(base, p) => match self.types.get(base) {
                Some(Type::Complex { content: Content::Elements(b), .. }) => vec![b, p],
                _ => vec![p],
            },
        };
        let mut names: Vec<(&Name, Option<&TypeRef>)> = vec![];
        parts.iter().for_each(|p| self.names(p, &mut names));
        let place = |c: &XNode| names.iter().position(|(m, _)| **m == name_of(c));
        let ch: Vec<XNode> = n.children().filter(|c| c.is_element()).collect();
        for c in &ch {
            if let Some(t) = place(c).and_then(|i| names[i].1) {
                self.reorder_in(*c, t, out);
            }
        }
        if !self.fits(&parts, &ch) && ch.iter().all(|c| place(c).is_some()) {
            let mut sorted = ch.clone();
            sorted.sort_by_key(place);
            if self.fits(&parts, &sorted) {
                out.push((n, sorted));
            }
        }
    }

    fn fits(&self, parts: &[&Particle], ch: &[XNode]) -> bool {
        let mut m = Matcher { schema: self, ch, expected: vec![], far: 0, found: vec![] };
        parts.iter().try_fold(0, |pos, p| m.repeat(p, pos)) == Some(ch.len())
    }

    /// Alle Elemente eines Inhaltsmodells in der Reihenfolge des Schemas
    fn names<'s>(&'s self, p: &'s Particle, out: &mut Vec<(&'s Name, Option<&'s TypeRef>)>) {
        match &p.kind {
            Kind::Element(n, t) => out.push((n, Some(t))),
            Kind::Ref(n) => out.push((n, self.elements.get(n))),
            Kind::Sequence(v) | Kind::Choice(v) => v.iter().for_each(|p| self.names(p, out)),
            Kind::Any => {}
        }
    }

    fn resolve<'s>(&'s self, t: &'s TypeRef) -> Option<&'s Type> {
        match t {
            TypeRef::Inline(t) => Some(t),
            TypeRef::Named(n) => self.types.get(n),
        }
    }

    fn element(&self, n: XNode, t: &TypeRef, out: &mut Vec<Violation>) {
        // Schutz des Meldungsspeichers bei völlig unpassenden Dateien
        if out.len() >= 200 {
            return;
        }
        let Some(ty) = self.resolve(t) else {
            let TypeRef::Named(name) = t else { unreachable!() };
            self.no_children(&n, out);
            if name.0 == XS
                && let Err(e) = builtin(&name.1, &text(&n))
            {
                add(out, &n, e);
            }
            return;
        };
        match ty {
            Type::Simple(s) => {
                self.no_children(&n, out);
                self.attributes(&n, &[], out);
                if let Err(e) = self.simple(s, &text(&n)) {
                    add(out, &n, e);
                }
            }
            Type::Complex { content, attrs } => {
                let mut all: Vec<&Attr> = attrs.iter().collect();
                match content {
                    Content::Text(base) => {
                        // Attribute und Grundtyp entlang der Basistypen einsammeln
                        let mut base = base;
                        while let Some(Type::Complex { content: Content::Text(b), attrs }) = self.types.get(base) {
                            for a in attrs {
                                if !all.iter().any(|x| x.name == a.name) {
                                    all.push(a);
                                }
                            }
                            base = b;
                        }
                        self.no_children(&n, out);
                        if let Err(e) = self.value(base, &text(&n)) {
                            add(out, &n, e);
                        }
                    }
                    Content::Elements(p) => self.children(n, &[p], out),
                    Content::Extends(base, p) => match self.types.get(base) {
                        Some(Type::Complex { content: Content::Elements(b), .. }) => self.children(n, &[b, p], out),
                        _ => self.children(n, &[p], out),
                    },
                }
                let all: Vec<Attr> = all.into_iter().cloned().collect();
                self.attributes(&n, &all, out);
            }
        }
    }

    fn no_children(&self, n: &XNode, out: &mut Vec<Violation>) {
        if let Some(c) = n.children().find(|c| c.is_element()) {
            add(out, &c, format!("Element {} ist hier nicht erlaubt", c.tag_name().name()));
        }
    }

    fn attributes(&self, n: &XNode, allowed: &[Attr], out: &mut Vec<Violation>) {
        for a in n.attributes() {
            if a.namespace() == Some(XSI) {
                continue;
            }
            match allowed.iter().find(|x| x.name == a.name() && a.namespace().is_none()) {
                None => add(out, n, format!("Attribut „{}“ ist hier nicht erlaubt", a.name())),
                Some(Attr { ty: Some(t), .. }) => {
                    if let Err(e) = self.value(t, a.value()) {
                        add(out, n, format!("Attribut „{}“: {e}", a.name()));
                    }
                }
                _ => {}
            }
        }
        for a in allowed {
            if a.required && n.attribute(a.name.as_str()).is_none() {
                add(out, n, format!("Pflichtattribut „{}“ fehlt", a.name));
            }
        }
    }

    fn children(&self, n: XNode, parts: &[&Particle], out: &mut Vec<Violation>) {
        if n.children().any(|c| c.is_text() && !c.text().unwrap_or("").trim().is_empty()) {
            add(out, &n, "Text ist in diesem Element nicht erlaubt".into());
        }
        let ch: Vec<XNode> = n.children().filter(|c| c.is_element()).collect();
        let mut m = Matcher { schema: self, ch: &ch, expected: vec![], far: 0, found: vec![] };
        let mut pos = 0;
        let mut ok = true;
        for p in parts {
            match m.repeat(p, pos) {
                Some(q) => pos = q,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        let found = std::mem::take(&mut m.found);
        for (i, t) in found {
            self.element(ch[i], t, out);
        }
        if !ok || pos < ch.len() {
            let mut exp = m.expected.clone();
            exp.dedup();
            let more = if exp.len() > 6 { " …" } else { "" };
            let list = exp.iter().take(6).copied().collect::<Vec<_>>().join(", ");
            let far = m.far.max(pos);
            match ch.get(far) {
                Some(c) => {
                    let hint = if list.is_empty() { String::new() } else { format!("; möglich wäre: {list}{more}") };
                    let what = format!("Element {} ist an dieser Stelle nicht erlaubt{hint}", c.tag_name().name());
                    add(out, c, what);
                }
                None => add(out, &n, format!("Inhalt unvollständig; es fehlt: {list}{more}")),
            }
        }
    }

    fn value(&self, ty: &Name, v: &str) -> Res<()> {
        if ty.0 == XS {
            return builtin(&ty.1, v);
        }
        match self.types.get(ty) {
            Some(Type::Simple(s)) => self.simple(s, v),
            _ => Ok(()),
        }
    }

    fn simple(&self, s: &Simple, v: &str) -> Res<()> {
        if let Some(b) = &s.base {
            self.value(b, v)?;
        }
        let v = v.trim();
        if !s.enums.is_empty() && !s.enums.iter().any(|e| e == v) {
            return Err(format!("Wert „{v}“ steht nicht in der Codeliste"));
        }
        if !s.patterns.is_empty() && !s.patterns.iter().any(|p| p.is_match(v)) {
            return Err(format!("Wert „{v}“ hat nicht das vorgeschriebene Format"));
        }
        let len = v.chars().count();
        if s.min_len.is_some_and(|m| len < m) || s.max_len.is_some_and(|m| len > m) {
            return Err(format!("Wert „{v}“ hat eine unzulässige Länge"));
        }
        if s.fraction.is_some_and(|m| v.split_once('.').is_some_and(|x| x.1.len() > m)) {
            return Err(format!("Wert „{v}“ hat zu viele Nachkommastellen"));
        }
        Ok(())
    }
}

/// Gleicht Kindelemente mit einem Inhaltsmodell ab. Die Schemas sind eindeutig
/// (Unique Particle Attribution), deshalb genügt gieriges Vorgehen ohne Rücksprung.
struct Matcher<'s, 'c, 'a> {
    schema: &'s Schema,
    ch: &'c [XNode<'a>],
    /// An der am weitesten erreichten Stelle erwartete Elemente
    expected: Vec<&'s str>,
    far: usize,
    found: Vec<(usize, &'s TypeRef)>,
}

impl<'s> Matcher<'s, '_, '_> {
    fn repeat(&mut self, p: &'s Particle, mut pos: usize) -> Option<usize> {
        let mut count = 0;
        while count < p.max {
            let mark = self.found.len();
            match self.once(p, pos) {
                Some(q) => {
                    count += 1;
                    if q == pos {
                        // Leerer Treffer erfüllt beliebig viele Pflichtwiederholungen.
                        return Some(pos);
                    }
                    pos = q;
                }
                None => {
                    self.found.truncate(mark);
                    break;
                }
            }
        }
        (count >= p.min).then_some(pos)
    }

    fn single(&mut self, name: &'s Name, t: &'s TypeRef, pos: usize) -> Option<usize> {
        if self.ch.get(pos).is_some_and(|c| {
            c.tag_name().name() == name.1 && c.tag_name().namespace().unwrap_or("") == name.0
        }) {
            self.found.push((pos, t));
            return Some(pos + 1);
        }
        if pos > self.far {
            self.far = pos;
            self.expected.clear();
        }
        if pos == self.far {
            self.expected.push(&name.1);
        }
        None
    }

    fn once(&mut self, p: &'s Particle, pos: usize) -> Option<usize> {
        match &p.kind {
            Kind::Element(name, t) => self.single(name, t, pos),
            Kind::Ref(name) => {
                let t = self.schema.elements.get(name)?;
                self.single(name, t, pos)
            }
            // processContents lax/skip: Erweiterungen und Signaturen werden nicht geprüft.
            Kind::Any => (pos < self.ch.len()).then_some(pos + 1),
            Kind::Sequence(v) => v.iter().try_fold(pos, |pos, p| self.repeat(p, pos)),
            Kind::Choice(v) => {
                let mut empty = None;
                for p in v {
                    let mark = self.found.len();
                    match self.repeat(p, pos) {
                        Some(q) if q > pos => return Some(q),
                        Some(q) => empty = Some(q),
                        None => self.found.truncate(mark),
                    }
                }
                empty
            }
        }
    }
}

struct Loader {
    tns: String,
    qualified: bool,
}

impl Loader {
    fn element_type(&self, n: &XNode) -> Res<TypeRef> {
        if let Some(t) = n.attribute("type") {
            return Ok(TypeRef::Named(qname(n, t)));
        }
        match kids(*n).find(|c| c.tag_name().name().ends_with("Type")) {
            Some(t) => Ok(TypeRef::Inline(Box::new(self.type_(&t)?))),
            None => Ok(TypeRef::Named((XS.into(), "anyType".into()))),
        }
    }

    fn type_(&self, n: &XNode) -> Res<Type> {
        if n.tag_name().name() == "simpleType" {
            return Ok(Type::Simple(kids(*n).find(|c| c.tag_name().name() == "restriction").map_or(
                Ok(Simple::default()),
                |r| self.restriction(&r),
            )?));
        }
        let mut content = Content::Elements(Particle { min: 1, max: 1, kind: Kind::Sequence(vec![]) });
        let mut attrs = self.attrs(n);
        for c in kids(*n) {
            match c.tag_name().name() {
                "sequence" | "choice" => content = Content::Elements(self.particle(&c)?),
                k @ ("simpleContent" | "complexContent") => {
                    let e = kids(c)
                        .find(|e| matches!(e.tag_name().name(), "extension" | "restriction"))
                        .ok_or("extension fehlt")?;
                    let base = qname(&e, e.attribute("base").ok_or("base fehlt")?);
                    attrs.extend(self.attrs(&e));
                    content = if k == "simpleContent" {
                        Content::Text(base)
                    } else {
                        let p = kids(e).find(|p| matches!(p.tag_name().name(), "sequence" | "choice"));
                        let none = Particle { min: 1, max: 1, kind: Kind::Sequence(vec![]) };
                        Content::Extends(base, p.map_or(Ok(none), |p| self.particle(&p))?)
                    };
                }
                _ => {}
            }
        }
        Ok(Type::Complex { content, attrs })
    }

    fn attrs(&self, n: &XNode) -> Vec<Attr> {
        kids(*n)
            .filter(|a| a.tag_name().name() == "attribute")
            .filter_map(|a| {
                Some(Attr {
                    name: a.attribute("name")?.to_string(),
                    ty: a.attribute("type").map(|t| qname(&a, t)),
                    required: a.attribute("use") == Some("required"),
                })
            })
            .collect()
    }

    fn restriction(&self, r: &XNode) -> Res<Simple> {
        let mut s = Simple { base: r.attribute("base").map(|b| qname(r, b)), ..Default::default() };
        for f in kids(*r) {
            let v = f.attribute("value").unwrap_or("");
            match f.tag_name().name() {
                "enumeration" => s.enums.push(v.to_string()),
                "pattern" => s.patterns.push(Regex::new(&format!("^(?:{v})$")).map_err(|e| e.to_string())?),
                "minLength" => s.min_len = v.parse().ok(),
                "maxLength" => s.max_len = v.parse().ok(),
                "length" => (s.min_len, s.max_len) = (v.parse().ok(), v.parse().ok()),
                "fractionDigits" => s.fraction = v.parse().ok(),
                _ => {}
            }
        }
        Ok(s)
    }

    fn particle(&self, n: &XNode) -> Res<Particle> {
        let min = n.attribute("minOccurs").map_or(Ok(1), str::parse).map_err(|_| "minOccurs")?;
        let max = match n.attribute("maxOccurs") {
            Some("unbounded") => usize::MAX,
            m => m.map_or(Ok(1), str::parse).map_err(|_| "maxOccurs")?,
        };
        let group = || -> Res<Vec<Particle>> { kids(*n).filter(|c| c.tag_name().name() != "annotation").map(|c| self.particle(&c)).collect() };
        let kind = match n.tag_name().name() {
            "element" => match n.attribute("ref") {
                Some(r) => Kind::Ref(qname(n, r)),
                None => {
                    let ns = if self.qualified { self.tns.clone() } else { String::new() };
                    Kind::Element((ns, n.attribute("name").ok_or("Name fehlt")?.into()), self.element_type(n)?)
                }
            },
            "sequence" => Kind::Sequence(group()?),
            "choice" => Kind::Choice(group()?),
            "any" => Kind::Any,
            x => return Err(format!("xs:{x} nicht unterstützt")),
        };
        Ok(Particle { min, max, kind })
    }
}

fn name_of(n: &XNode) -> Name {
    (n.tag_name().namespace().unwrap_or("").to_string(), n.tag_name().name().to_string())
}

fn text(n: &XNode) -> String {
    n.children().filter_map(|c| if c.is_text() { c.text() } else { None }).collect()
}

fn add(out: &mut Vec<Violation>, n: &XNode, text: String) {
    out.push(Violation { location: location(&Node::Tree(*n)), text });
}

fn builtin(ty: &str, v: &str) -> Res<()> {
    let t = v.trim();
    let short: String = t.chars().take(60).collect();
    let bad = |what: &str| Err(format!("„{short}“ ist {what}"));
    match ty {
        "decimal" if parse_decimal(t).is_err() => bad("keine Dezimalzahl"),
        "integer" | "nonNegativeInteger" | "positiveInteger"
            if t.contains('.') || parse_decimal(t).map_or(true, |d| ty != "integer" && d < BigDecimal::from(0)) =>
        {
            bad("keine zulässige Ganzzahl")
        }
        "float" | "double" if t.parse::<f64>().is_err() => bad("keine Zahl"),
        "boolean" if !matches!(t, "true" | "false" | "1" | "0") => bad("kein Wahrheitswert (true/false)"),
        "date" if parse_date(t).is_none() => bad("kein gültiges Datum (JJJJ-MM-TT)"),
        "dateTime" if t.get(..10).and_then(parse_date).is_none() || t.as_bytes().get(10) != Some(&b'T') => {
            bad("kein gültiger Zeitpunkt")
        }
        "time" if t.len() < 8 || t.as_bytes()[2] != b':' => bad("keine gültige Uhrzeit"),
        "base64Binary" if decode_base64(t).is_none() => Err("Inhalt ist kein gültiges Base64".into()),
        _ => Ok(()),
    }
}

pub fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(clean).ok()
}
