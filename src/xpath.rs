//! XPath-2.0-Interpreter in dem Umfang, den die offiziellen Schematron-Regeln brauchen.
//!
//! Abweichung vom Standard: Kein statisches Typsystem. Laufzeitfehler (z. B. `xs:decimal('abc')`)
//! kommen als `Err` zurück; der Aufrufer meldet sie als nicht auswertbare Regel.

use bigdecimal::num_bigint::BigInt;
use bigdecimal::{BigDecimal, RoundingMode, Signed, ToPrimitive, Zero};
use regex::Regex;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;
use std::str::FromStr;

pub type Res<T> = Result<T, String>;
pub type XNode<'a> = roxmltree::Node<'a, 'a>;
/// Präfix -> Namensraum
pub type Namespaces = HashMap<String, String>;

// ---------------------------------------------------------------- Werte

#[derive(Clone, Copy)]
pub enum Node<'a> {
    Tree(XNode<'a>),
    /// Element und Index des Attributs
    Attr(XNode<'a>, usize),
}

impl<'a> Node<'a> {
    pub fn key(&self) -> (u32, usize) {
        match self {
            Node::Tree(n) => (n.id().get(), 0),
            Node::Attr(n, i) => (n.id().get(), i + 1),
        }
    }

    pub fn string(&self) -> String {
        match self {
            Node::Attr(n, i) => n.attributes().nth(*i).map_or("", |a| a.value()).to_string(),
            Node::Tree(n) if n.is_element() || n.is_root() => {
                n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect()
            }
            Node::Tree(n) => n.text().unwrap_or("").to_string(),
        }
    }

    fn local_name(&self) -> &'a str {
        match self {
            Node::Tree(n) => n.tag_name().name(),
            Node::Attr(n, i) => n.attributes().nth(*i).map_or("", |a| a.name()),
        }
    }

    fn namespace(&self) -> &'a str {
        match self {
            Node::Tree(n) => n.tag_name().namespace().unwrap_or(""),
            Node::Attr(n, i) => n.attributes().nth(*i).and_then(|a| a.namespace()).unwrap_or(""),
        }
    }

    pub fn name(&self) -> String {
        let (Node::Tree(n) | Node::Attr(n, _)) = self;
        let ns = self.namespace();
        match n.lookup_prefix(ns) {
            Some(p) if !ns.is_empty() && !p.is_empty() => format!("{p}:{}", self.local_name()),
            _ => self.local_name().to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Num {
    Int(BigInt),
    Dec(BigDecimal),
    Dbl(f64),
}

impl Num {
    fn f64(&self) -> f64 {
        match self {
            Num::Int(i) => i.to_f64().unwrap_or(f64::NAN),
            // Über die Textform: korrekt gerundet, anders als to_f64() bei langen Dezimalzahlen.
            Num::Dec(d) => d.to_string().parse().unwrap_or(f64::NAN),
            Num::Dbl(f) => *f,
        }
    }

    fn dec(&self) -> Res<BigDecimal> {
        match self {
            Num::Int(i) => Ok(BigDecimal::from(i.clone())),
            Num::Dec(d) => Ok(d.clone()),
            Num::Dbl(f) => BigDecimal::try_from(*f).map_err(|_| format!("{f} ist keine Dezimalzahl")),
        }
    }

    fn cmp(&self, o: &Num) -> Option<Ordering> {
        match (self, o) {
            (Num::Dbl(_), _) | (_, Num::Dbl(_)) => self.f64().partial_cmp(&o.f64()),
            _ => Some(self.dec().ok()?.cmp(&o.dec().ok()?)),
        }
    }

    fn string(&self) -> String {
        match self {
            Num::Int(i) => i.to_string(),
            Num::Dec(d) => d.normalized().to_plain_string(),
            Num::Dbl(f) if f.is_nan() => "NaN".into(),
            Num::Dbl(f) if f.is_infinite() => if *f > 0.0 { "INF" } else { "-INF" }.into(),
            Num::Dbl(f) if *f == 0.0 || (1e-6..1e6).contains(&f.abs()) => format!("{f}"),
            Num::Dbl(f) => format!("{f:E}"),
        }
    }
}

#[derive(Clone)]
pub enum Item<'a> {
    Node(Node<'a>),
    Str(Rc<str>),
    /// xs:untypedAtomic: Inhalt eines Knotens ohne Schemabindung
    Untyped(Rc<str>),
    Bool(bool),
    Num(Num),
    Date((i32, u8, u8)),
}

pub type Seq<'a> = Vec<Item<'a>>;

impl<'a> Item<'a> {
    fn atomize(self) -> Item<'a> {
        match self {
            Item::Node(n) => Item::Untyped(n.string().into()),
            i => i,
        }
    }

    pub fn string(&self) -> String {
        match self {
            Item::Node(n) => n.string(),
            Item::Str(s) | Item::Untyped(s) => s.to_string(),
            Item::Bool(b) => b.to_string(),
            Item::Num(n) => n.string(),
            Item::Date((y, m, d)) => format!("{y:04}-{m:02}-{d:02}"),
        }
    }
}

fn str_item<'a>(s: impl Into<Rc<str>>) -> Seq<'a> {
    vec![Item::Str(s.into())]
}

fn int<'a>(i: impl Into<BigInt>) -> Seq<'a> {
    vec![Item::Num(Num::Int(i.into()))]
}

/// Effective Boolean Value
pub fn ebv(s: &[Item]) -> Res<bool> {
    match s {
        [] => Ok(false),
        [Item::Node(_), ..] => Ok(true),
        [Item::Bool(b)] => Ok(*b),
        [Item::Str(s) | Item::Untyped(s)] => Ok(!s.is_empty()),
        [Item::Num(Num::Dbl(f))] => Ok(*f != 0.0 && !f.is_nan()),
        [Item::Num(n)] => Ok(!n.dec()?.is_zero()),
        _ => Err("Wert hat keinen Wahrheitswert".into()),
    }
}

// ---------------------------------------------------------------- Umwandlungen

pub fn parse_decimal(s: &str) -> Res<BigDecimal> {
    let t = s.trim();
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    let ok = digits.bytes().any(|b| b.is_ascii_digit())
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && digits.bytes().filter(|b| *b == b'.').count() <= 1
        && digits.len() <= 1000;
    if !ok {
        return Err(format!("„{}“ ist keine Dezimalzahl", shorten(s)));
    }
    BigDecimal::from_str(t.strip_prefix('+').unwrap_or(t)).map_err(|e| e.to_string())
}

fn parse_double(s: &str) -> Option<f64> {
    let t = s.trim();
    match t {
        "INF" => Some(f64::INFINITY),
        "-INF" => Some(f64::NEG_INFINITY),
        "NaN" => Some(f64::NAN),
        _ if t.bytes().all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b)) => t.parse().ok(),
        _ => None,
    }
}

/// JJJJ-MM-TT, optional mit Zeitzone; prüft den Kalender.
pub fn parse_date(s: &str) -> Option<(i32, u8, u8)> {
    let t = s.trim();
    let (d, tz) = (t.get(..10)?, t.get(10..)?);
    let b = d.as_bytes();
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    if !(tz.is_empty() || tz == "Z" || (tz.len() == 6 && tz.starts_with(['+', '-']) && tz.as_bytes()[3] == b':')) {
        return None;
    }
    let num = |r: std::ops::Range<usize>| {
        let p = &d[r];
        p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse::<i32>().ok()).flatten()
    };
    let (y, m, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max = match m {
        2 => 28 + leap as i32,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    (1..=max).contains(&day).then_some((y, m as u8, day as u8))
}

fn shorten(s: &str) -> String {
    if s.chars().count() > 60 { s.chars().take(60).collect::<String>() + "…" } else { s.to_string() }
}

fn cast<'a>(i: Item<'a>, ty: &str) -> Res<Item<'a>> {
    let i = i.atomize();
    let err = |i: &Item| format!("„{}“ ist kein gültiger Wert für {ty}", shorten(&i.string()));
    Ok(match ty {
        "xs:string" => Item::Str(i.string().into()),
        "xs:untypedAtomic" | "xs:anyAtomicType" => i,
        "xs:decimal" => match &i {
            Item::Num(n) => Item::Num(Num::Dec(n.dec()?)),
            Item::Bool(b) => Item::Num(Num::Dec(BigDecimal::from(*b as i32))),
            _ => Item::Num(Num::Dec(parse_decimal(&i.string())?)),
        },
        "xs:integer" => match &i {
            Item::Num(n) => {
                let (n, _) = n.dec()?.with_scale_round(0, RoundingMode::Down).into_bigint_and_scale();
                Item::Num(Num::Int(n))
            }
            Item::Bool(b) => Item::Num(Num::Int((*b as i32).into())),
            _ => {
                let s = i.string();
                if s.contains('.') {
                    return Err(err(&i));
                }
                Item::Num(Num::Int(parse_decimal(&s).map_err(|_| err(&i))?.with_scale(0).into_bigint_and_scale().0))
            }
        },
        "xs:double" => match &i {
            Item::Num(n) => Item::Num(Num::Dbl(n.f64())),
            Item::Bool(b) => Item::Num(Num::Dbl(*b as u8 as f64)),
            _ => Item::Num(Num::Dbl(parse_double(&i.string()).ok_or_else(|| err(&i))?)),
        },
        "xs:boolean" => match (&i, i.string().trim()) {
            (Item::Bool(_), _) => i,
            (Item::Num(_), _) => Item::Bool(ebv(&[i])?),
            (_, "true" | "1") => Item::Bool(true),
            (_, "false" | "0") => Item::Bool(false),
            _ => return Err(err(&i)),
        },
        "xs:date" => Item::Date(parse_date(&i.string()).ok_or_else(|| err(&i))?),
        _ => return Err(format!("Typ {ty} nicht unterstützt")),
    })
}

fn zero_or_one<'a>(s: Seq<'a>, what: &str) -> Res<Option<Item<'a>>> {
    if s.len() > 1 {
        return Err(format!("{what}: höchstens ein Wert erlaubt, {} gefunden", s.len()));
    }
    Ok(s.into_iter().next().map(Item::atomize))
}

fn numeric(i: Item) -> Res<Num> {
    match i {
        Item::Num(n) => Ok(n),
        Item::Untyped(s) => {
            parse_double(&s).map(Num::Dbl).ok_or_else(|| format!("„{}“ ist keine Zahl", shorten(&s)))
        }
        i => Err(format!("„{}“ ist keine Zahl", shorten(&i.string()))),
    }
}

// ---------------------------------------------------------------- Syntaxbaum

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ar {
    Add,
    Sub,
    Mul,
    Div,
    IDiv,
    Mod,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis {
    Child,
    Attribute,
    SelfAxis,
    Parent,
    Ancestor,
    AncestorOrSelf,
    Descendant,
    DescendantOrSelf,
    FollowingSibling,
    PrecedingSibling,
    Following,
    Preceding,
}

#[derive(Clone, Debug)]
pub enum Test {
    /// Namensraum und lokaler Name, `None` = beliebig
    Name(Option<String>, Option<String>),
    Text,
    AnyNode,
    Comment,
}

#[derive(Clone, Debug)]
pub enum Step {
    Axis(Axis, Test, Vec<Expr>),
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub enum Expr {
    Str(Rc<str>),
    Num(Num),
    Var(String),
    Context,
    Seq(Vec<Expr>),
    Or(Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    General(Op, Box<Expr>, Box<Expr>),
    Value(Op, Box<Expr>, Box<Expr>),
    Arith(Ar, Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
    Union(Box<Expr>, Box<Expr>),
    Range(Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    For(Vec<(String, Expr)>, Box<Expr>),
    /// `every` (true) oder `some` (false)
    Quant(bool, Vec<(String, Expr)>, Box<Expr>),
    /// Beginnt der Pfad an der Wurzel?
    Path(bool, Vec<Step>),
    Filter(Box<Expr>, Vec<Expr>),
    Call(String, Vec<Expr>),
    /// castable (true) oder cast (false); letztes Feld: leere Sequenz erlaubt
    Cast(bool, Box<Expr>, String, bool),
}

impl Expr {
    /// Macht aus einem Schematron-Kontext („match pattern“) einen auswählenden Ausdruck:
    /// relative Pfade treffen überall im Dokument.
    pub fn into_pattern(self) -> Expr {
        match self {
            Expr::Union(a, b) => Expr::Union(Box::new(a.into_pattern()), Box::new(b.into_pattern())),
            Expr::Path(false, mut steps) => {
                steps.insert(0, Step::Axis(Axis::DescendantOrSelf, Test::AnyNode, vec![]));
                Expr::Path(true, merge_descendants(steps))
            }
            e => e,
        }
    }

    /// Hängt das Ergebnis als Prädikat sicher nicht von der Position ab?
    fn position_free(&self) -> bool {
        let boolean = match self {
            Expr::General(..) | Expr::Value(..) | Expr::And(..) | Expr::Or(..) | Expr::Quant(..) => true,
            Expr::Path(_, steps) => matches!(steps.last(), Some(Step::Axis(..))),
            Expr::Call(n, _) => matches!(n.as_str(), "not" | "exists" | "boolean" | "matches" | "contains"),
            _ => false,
        };
        let text = format!("{self:?}");
        boolean && !text.contains("Call(\"last\"") && !text.contains("Call(\"position\"")
    }
}

/// Fasst `//x[…]` zu `descendant::x[…]` zusammen, wenn kein Prädikat die Position braucht.
/// Dafür gibt es ab der Wurzel den Namensindex.
fn merge_descendants(steps: Vec<Step>) -> Vec<Step> {
    let mut out: Vec<Step> = vec![];
    for s in steps {
        match (out.last(), s) {
            (Some(Step::Axis(Axis::DescendantOrSelf, Test::AnyNode, p)), Step::Axis(Axis::Child, t, q))
                if p.is_empty() && q.iter().all(Expr::position_free) =>
            {
                out.pop();
                out.push(Step::Axis(Axis::Descendant, t, q));
            }
            (_, s) => out.push(s),
        }
    }
    out
}

// ---------------------------------------------------------------- Parser

pub fn parse(src: &str, ns: &Namespaces) -> Res<Expr> {
    let mut p = Parser { s: src.chars().collect(), i: 0, ns };
    let e = p.expr()?;
    p.ws();
    if p.i < p.s.len() {
        return Err(p.err("unerwartetes Zeichen"));
    }
    Ok(e)
}

struct Parser<'n> {
    s: Vec<char>,
    i: usize,
    ns: &'n Namespaces,
}

fn name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

impl Parser<'_> {
    fn err(&self, m: &str) -> String {
        let near: String = self.s[self.i.min(self.s.len())..].iter().take(40).collect();
        format!("XPath: {m} bei „{near}“")
    }

    fn ws(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_whitespace() {
                self.i += 1;
            }
            if !(self.at(0) == '(' && self.at(1) == ':') {
                return;
            }
            let mut depth = 0;
            while self.i < self.s.len() {
                match (self.at(0), self.at(1)) {
                    ('(', ':') => depth += 1,
                    (':', ')') => depth -= 1,
                    _ => {
                        self.i += 1;
                        continue;
                    }
                }
                self.i += 2;
                if depth == 0 {
                    break;
                }
            }
        }
    }

    fn at(&self, o: usize) -> char {
        self.s.get(self.i + o).copied().unwrap_or('\0')
    }

    fn eat(&mut self, t: &str) -> bool {
        self.ws();
        if t.chars().enumerate().all(|(k, c)| self.at(k) == c) {
            self.i += t.chars().count();
            return true;
        }
        false
    }

    fn expect(&mut self, t: &str) -> Res<()> {
        if self.eat(t) { Ok(()) } else { Err(self.err(&format!("„{t}“ erwartet"))) }
    }

    /// Schlüsselwort als ganzes Wort
    fn word(&mut self, w: &str) -> bool {
        self.ws();
        let n = w.len();
        if w.chars().enumerate().all(|(k, c)| self.at(k) == c) && !name_char(self.at(n)) && self.at(n) != ':' {
            self.i += n;
            return true;
        }
        false
    }

    fn word_then(&mut self, w: &str, next: char) -> bool {
        let save = self.i;
        if self.word(w) {
            self.ws();
            if self.at(0) == next {
                return true;
            }
        }
        self.i = save;
        false
    }

    fn ncname(&mut self) -> Option<String> {
        if !name_start(self.at(0)) {
            return None;
        }
        let a = self.i;
        while name_char(self.at(0)) {
            self.i += 1;
        }
        Some(self.s[a..self.i].iter().collect())
    }

    fn qname(&mut self) -> Option<String> {
        self.ws();
        let mut n = self.ncname()?;
        if self.at(0) == ':' && name_start(self.at(1)) {
            self.i += 1;
            n = format!("{n}:{}", self.ncname()?);
        }
        Some(n)
    }

    fn expr(&mut self) -> Res<Expr> {
        let mut v = vec![self.single()?];
        while self.eat(",") {
            v.push(self.single()?);
        }
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Expr::Seq(v) })
    }

    fn bindings(&mut self, kw: &str) -> Res<Vec<(String, Expr)>> {
        let mut v = vec![];
        loop {
            self.expect("$")?;
            let n = self.qname().ok_or_else(|| self.err("Variablenname erwartet"))?;
            if !self.word(kw) {
                return Err(self.err(&format!("„{kw}“ erwartet")));
            }
            v.push((n, self.single()?));
            if !self.eat(",") {
                return Ok(v);
            }
        }
    }

    fn single(&mut self) -> Res<Expr> {
        if self.word_then("for", '$') {
            let b = self.bindings("in")?;
            if !self.word("return") {
                return Err(self.err("„return“ erwartet"));
            }
            return Ok(Expr::For(b, Box::new(self.single()?)));
        }
        for (kw, every) in [("some", false), ("every", true)] {
            if self.word_then(kw, '$') {
                let b = self.bindings("in")?;
                if !self.word("satisfies") {
                    return Err(self.err("„satisfies“ erwartet"));
                }
                return Ok(Expr::Quant(every, b, Box::new(self.single()?)));
            }
        }
        if self.word_then("if", '(') {
            self.expect("(")?;
            let c = self.expr()?;
            self.expect(")")?;
            if !self.word("then") {
                return Err(self.err("„then“ erwartet"));
            }
            let a = self.single()?;
            if !self.word("else") {
                return Err(self.err("„else“ erwartet"));
            }
            return Ok(Expr::If(Box::new(c), Box::new(a), Box::new(self.single()?)));
        }
        self.or()
    }

    fn or(&mut self) -> Res<Expr> {
        let mut l = self.and()?;
        while self.word("or") {
            l = Expr::Or(Box::new(l), Box::new(self.and()?));
        }
        Ok(l)
    }

    fn and(&mut self) -> Res<Expr> {
        let mut l = self.comparison()?;
        while self.word("and") {
            l = Expr::And(Box::new(l), Box::new(self.comparison()?));
        }
        Ok(l)
    }

    fn comparison(&mut self) -> Res<Expr> {
        let l = self.range()?;
        for (t, op) in
            [("!=", Op::Ne), ("<=", Op::Le), (">=", Op::Ge), ("=", Op::Eq), ("<", Op::Lt), (">", Op::Gt)]
        {
            if self.eat(t) {
                return Ok(Expr::General(op, Box::new(l), Box::new(self.range()?)));
            }
        }
        for (t, op) in
            [("eq", Op::Eq), ("ne", Op::Ne), ("lt", Op::Lt), ("le", Op::Le), ("gt", Op::Gt), ("ge", Op::Ge)]
        {
            if self.word(t) {
                return Ok(Expr::Value(op, Box::new(l), Box::new(self.range()?)));
            }
        }
        Ok(l)
    }

    fn range(&mut self) -> Res<Expr> {
        let l = self.additive()?;
        if self.word("to") {
            return Ok(Expr::Range(Box::new(l), Box::new(self.additive()?)));
        }
        Ok(l)
    }

    fn additive(&mut self) -> Res<Expr> {
        let mut l = self.multiplicative()?;
        loop {
            let op = if self.eat("+") {
                Ar::Add
            } else if self.eat("-") {
                Ar::Sub
            } else {
                return Ok(l);
            };
            l = Expr::Arith(op, Box::new(l), Box::new(self.multiplicative()?));
        }
    }

    fn multiplicative(&mut self) -> Res<Expr> {
        let mut l = self.union()?;
        loop {
            let op = if self.eat("*") {
                Ar::Mul
            } else if self.word("div") {
                Ar::Div
            } else if self.word("idiv") {
                Ar::IDiv
            } else if self.word("mod") {
                Ar::Mod
            } else {
                return Ok(l);
            };
            l = Expr::Arith(op, Box::new(l), Box::new(self.union()?));
        }
    }

    fn union(&mut self) -> Res<Expr> {
        let mut l = self.casts()?;
        while self.eat("|") || self.word("union") {
            l = Expr::Union(Box::new(l), Box::new(self.casts()?));
        }
        Ok(l)
    }

    fn casts(&mut self) -> Res<Expr> {
        let l = self.unary()?;
        for (kw, castable) in [("castable", true), ("cast", false)] {
            if self.word(kw) {
                if !self.word("as") {
                    return Err(self.err("„as“ erwartet"));
                }
                let t = self.qname().ok_or_else(|| self.err("Typname erwartet"))?;
                let opt = self.eat("?");
                return Ok(Expr::Cast(castable, Box::new(l), t, opt));
            }
        }
        Ok(l)
    }

    fn unary(&mut self) -> Res<Expr> {
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat("+") {
            return self.unary();
        }
        self.path()
    }

    fn path(&mut self) -> Res<Expr> {
        let any = || Step::Axis(Axis::DescendantOrSelf, Test::AnyNode, vec![]);
        let mut steps = vec![];
        let mut root = false;
        if self.eat("//") {
            root = true;
            steps.push(any());
        } else if self.eat("/") {
            root = true;
            self.ws();
            let c = self.at(0);
            if !(name_start(c) || matches!(c, '*' | '@' | '.' | '(' | '$')) {
                return Ok(Expr::Path(true, vec![]));
            }
        }
        loop {
            steps.push(self.step()?);
            if self.eat("//") {
                steps.push(any());
            } else if !self.eat("/") {
                break;
            }
        }
        let mut out = merge_descendants(steps);
        if !root && out.len() == 1 && matches!(out[0], Step::Expr(_)) {
            let Some(Step::Expr(e)) = out.pop() else { unreachable!() };
            return Ok(e);
        }
        Ok(Expr::Path(root, out))
    }

    fn predicates(&mut self) -> Res<Vec<Expr>> {
        let mut v = vec![];
        while self.eat("[") {
            v.push(self.expr()?);
            self.expect("]")?;
        }
        Ok(v)
    }

    fn step(&mut self) -> Res<Step> {
        self.ws();
        if self.eat("..") {
            return Ok(Step::Axis(Axis::Parent, Test::AnyNode, self.predicates()?));
        }
        if self.eat("@") {
            let t = self.node_test()?;
            return Ok(Step::Axis(Axis::Attribute, t, self.predicates()?));
        }
        let c = self.at(0);
        if name_start(c) {
            let save = self.i;
            let n = self.ncname().unwrap();
            if self.at(0) == ':' && self.at(1) == ':' {
                self.i += 2;
                let axis = match n.as_str() {
                    "child" => Axis::Child,
                    "attribute" => Axis::Attribute,
                    "self" => Axis::SelfAxis,
                    "parent" => Axis::Parent,
                    "ancestor" => Axis::Ancestor,
                    "ancestor-or-self" => Axis::AncestorOrSelf,
                    "descendant" => Axis::Descendant,
                    "descendant-or-self" => Axis::DescendantOrSelf,
                    "following-sibling" => Axis::FollowingSibling,
                    "preceding-sibling" => Axis::PrecedingSibling,
                    "following" => Axis::Following,
                    "preceding" => Axis::Preceding,
                    _ => return Err(self.err("unbekannte Achse")),
                };
                let t = self.node_test()?;
                return Ok(Step::Axis(axis, t, self.predicates()?));
            }
            self.i = save;
            let name = self.qname().unwrap();
            self.ws();
            let kind = matches!(name.as_str(), "text" | "node" | "comment" | "element");
            if self.at(0) == '(' && !kind {
                self.i += 1;
                let mut args = vec![];
                if !self.eat(")") {
                    loop {
                        args.push(self.single()?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                }
                let name = name.strip_prefix("fn:").unwrap_or(&name).to_string();
                return self.filtered(Expr::Call(name, args));
            }
            self.i = save;
        }
        if name_start(c) || c == '*' {
            let t = self.node_test()?;
            return Ok(Step::Axis(Axis::Child, t, self.predicates()?));
        }
        let e = match c {
            '(' => {
                self.i += 1;
                if self.eat(")") {
                    Expr::Seq(vec![])
                } else {
                    let e = self.expr()?;
                    self.expect(")")?;
                    e
                }
            }
            '$' => {
                self.i += 1;
                Expr::Var(self.qname().ok_or_else(|| self.err("Variablenname erwartet"))?)
            }
            '\'' | '"' => {
                self.i += 1;
                let mut t = String::new();
                loop {
                    if self.i >= self.s.len() {
                        return Err(self.err("Zeichenkette nicht beendet"));
                    }
                    let d = self.at(0);
                    self.i += 1;
                    if d == c {
                        if self.at(0) != c {
                            break;
                        }
                        self.i += 1;
                    }
                    t.push(d);
                }
                Expr::Str(t.into())
            }
            _ if c.is_ascii_digit() || (c == '.' && self.at(1).is_ascii_digit()) => self.number()?,
            '.' => {
                self.i += 1;
                Expr::Context
            }
            _ => return Err(self.err("Ausdruck erwartet")),
        };
        self.filtered(e)
    }

    fn filtered(&mut self, e: Expr) -> Res<Step> {
        let p = self.predicates()?;
        Ok(Step::Expr(if p.is_empty() { e } else { Expr::Filter(Box::new(e), p) }))
    }

    fn number(&mut self) -> Res<Expr> {
        let a = self.i;
        while self.at(0).is_ascii_digit() || self.at(0) == '.' {
            self.i += 1;
        }
        if matches!(self.at(0), 'e' | 'E') {
            self.i += 1;
            if matches!(self.at(0), '+' | '-') {
                self.i += 1;
            }
            while self.at(0).is_ascii_digit() {
                self.i += 1;
            }
        }
        let t: String = self.s[a..self.i].iter().collect();
        let bad = |_| format!("XPath: ungültige Zahl {t}");
        Ok(Expr::Num(if t.contains(['e', 'E']) {
            Num::Dbl(t.parse().map_err(|_| bad(()))?)
        } else if t.contains('.') {
            Num::Dec(parse_decimal(&t)?)
        } else {
            Num::Int(t.parse().map_err(|_| bad(()))?)
        }))
    }

    fn node_test(&mut self) -> Res<Test> {
        self.ws();
        if self.eat("*") {
            if self.at(0) == ':' {
                self.i += 1;
                return Ok(Test::Name(None, self.ncname()));
            }
            return Ok(Test::Name(None, None));
        }
        let a = self.ncname().ok_or_else(|| self.err("Name erwartet"))?;
        if self.at(0) == ':' && (name_start(self.at(1)) || self.at(1) == '*') {
            self.i += 1;
            let uri = self.ns.get(&a).cloned().ok_or_else(|| self.err(&format!("Präfix {a} unbekannt")))?;
            if self.at(0) == '*' {
                self.i += 1;
                return Ok(Test::Name(Some(uri), None));
            }
            return Ok(Test::Name(Some(uri), self.ncname()));
        }
        let save = self.i;
        if self.eat("(") {
            self.expect(")")?;
            return match a.as_str() {
                "text" => Ok(Test::Text),
                "node" => Ok(Test::AnyNode),
                "comment" => Ok(Test::Comment),
                "element" => Ok(Test::Name(None, None)),
                _ => Err(self.err("unbekannter Knotentest")),
            };
        }
        self.i = save;
        Ok(Test::Name(Some(String::new()), Some(a)))
    }
}

// ---------------------------------------------------------------- Benutzerfunktionen (xsl:function)

pub struct Function {
    pub params: Vec<(String, Option<String>)>,
    pub body: Vec<Instr>,
    pub result: Option<String>,
}

pub enum Instr {
    Var(String, Expr),
    /// Variable mit Rumpf statt `select`, Typ aus `as`
    VarBody(String, Vec<Instr>, Option<String>),
    Sequence(Expr),
    /// Zweige; ohne Bedingung = otherwise
    Choose(Vec<(Option<Expr>, Vec<Instr>)>),
}

fn convert<'a>(s: Seq<'a>, ty: &Option<String>) -> Res<Seq<'a>> {
    let Some(ty) = ty else { return Ok(s) };
    let base = ty.trim_end_matches(['?', '*', '+']);
    if !base.starts_with("xs:") {
        return Ok(s);
    }
    if s.len() > 1 && !ty.ends_with(['*', '+']) {
        return Err(format!("höchstens ein Wert vom Typ {ty} erlaubt"));
    }
    if s.is_empty() && !ty.ends_with(['*', '?']) {
        return Err(format!("Wert vom Typ {ty} fehlt"));
    }
    s.into_iter()
        .map(|i| match i.atomize() {
            i @ (Item::Untyped(_) | Item::Num(_)) => cast(i, base),
            i => Ok(i),
        })
        .collect()
}

// ---------------------------------------------------------------- Auswertung

pub struct Bound<'a> {
    name: String,
    value: Res<Seq<'a>>,
    next: Vars<'a>,
}

pub type Vars<'a> = Option<Rc<Bound<'a>>>;

/// Bindet eine Variable. Fehler werden erst bei der Verwendung wirksam.
pub fn bind<'a>(vars: &Vars<'a>, name: &str, value: Res<Seq<'a>>) -> Vars<'a> {
    Some(Rc::new(Bound { name: name.to_string(), value, next: vars.clone() }))
}

#[derive(Clone)]
pub struct Env<'a> {
    pub item: Option<Item<'a>>,
    pub pos: usize,
    pub size: usize,
    pub vars: Vars<'a>,
}

impl<'a> Env<'a> {
    pub fn new(n: Node<'a>, vars: Vars<'a>) -> Self {
        Env { item: Some(Item::Node(n)), pos: 1, size: 1, vars }
    }
}

pub struct Evaluator<'r, 'a> {
    pub root: XNode<'a>,
    functions: &'r HashMap<String, Function>,
    globals: Vars<'a>,
    /// Elemente nach lokalem Namen in Dokumentreihenfolge
    index: HashMap<&'a str, Vec<XNode<'a>>>,
    regexes: RefCell<HashMap<String, Rc<Regex>>>,
    depth: Cell<usize>,
}

impl<'r, 'a> Evaluator<'r, 'a> {
    pub fn new(root: XNode<'a>, functions: &'r HashMap<String, Function>, lets: &[(String, Expr)]) -> Self {
        let mut index: HashMap<&str, Vec<XNode>> = HashMap::new();
        for n in root.descendants().filter(|n| n.is_element()) {
            index.entry(n.tag_name().name()).or_default().push(n);
        }
        let mut ev =
            Evaluator { root, functions, globals: None, index, regexes: Default::default(), depth: Cell::new(0) };
        for (n, e) in lets {
            let v = ev.eval(e, &Env::new(Node::Tree(root), None));
            ev.globals = bind(&ev.globals, n, v);
        }
        ev
    }

    pub fn test(&self, e: &Expr, env: &Env<'a>) -> Res<bool> {
        match e {
            Expr::And(a, b) => match self.test(a, env) {
                Ok(false) => Ok(false),
                Ok(true) => self.test(b, env),
                // Die Reihenfolge ist laut Standard frei: ein falscher rechter Teil entscheidet.
                Err(x) => if self.test(b, env) == Ok(false) { Ok(false) } else { Err(x) },
            },
            Expr::Or(a, b) => match self.test(a, env) {
                Ok(true) => Ok(true),
                Ok(false) => self.test(b, env),
                Err(x) => if self.test(b, env) == Ok(true) { Ok(true) } else { Err(x) },
            },
            _ => ebv(&self.eval(e, env)?),
        }
    }

    pub fn eval(&self, e: &Expr, env: &Env<'a>) -> Res<Seq<'a>> {
        Ok(match e {
            Expr::Str(s) => vec![Item::Str(s.clone())],
            Expr::Num(n) => vec![Item::Num(n.clone())],
            Expr::Var(n) => {
                for start in [&env.vars, &self.globals] {
                    let mut v = start;
                    while let Some(b) = v {
                        if b.name == *n {
                            return b.value.clone();
                        }
                        v = &b.next;
                    }
                }
                return Err(format!("Variable ${n} unbekannt"));
            }
            Expr::Context => vec![env.item.clone().ok_or("kein Kontext")?],
            Expr::Seq(v) => {
                let mut out = vec![];
                for x in v {
                    out.extend(self.eval(x, env)?);
                }
                out
            }
            Expr::And(..) | Expr::Or(..) => vec![Item::Bool(self.test(e, env)?)],
            Expr::General(op, a, b) => {
                let (a, b) = (atoms(self.eval(a, env)?), atoms(self.eval(b, env)?));
                let mut error = None;
                for x in &a {
                    for y in &b {
                        match general(*op, x, y) {
                            Ok(true) => return Ok(vec![Item::Bool(true)]),
                            Ok(false) => {}
                            Err(m) => error = Some(m),
                        }
                    }
                }
                if let Some(m) = error {
                    return Err(m);
                }
                vec![Item::Bool(false)]
            }
            Expr::Value(op, a, b) => {
                let a = zero_or_one(self.eval(a, env)?, "Vergleich")?;
                let b = zero_or_one(self.eval(b, env)?, "Vergleich")?;
                match (a, b) {
                    (Some(a), Some(b)) => vec![Item::Bool(compare(*op, &a, &b)?)],
                    _ => vec![],
                }
            }
            Expr::Arith(op, a, b) => {
                let a = zero_or_one(self.eval(a, env)?, "Rechenoperation")?;
                let b = zero_or_one(self.eval(b, env)?, "Rechenoperation")?;
                match (a, b) {
                    (Some(a), Some(b)) => vec![Item::Num(arith(*op, numeric(a)?, numeric(b)?)?)],
                    _ => vec![],
                }
            }
            Expr::Neg(a) => match zero_or_one(self.eval(a, env)?, "Vorzeichen")? {
                Some(a) => vec![Item::Num(match numeric(a)? {
                    Num::Int(i) => Num::Int(-i),
                    Num::Dec(d) => Num::Dec(-d),
                    Num::Dbl(f) => Num::Dbl(-f),
                })],
                None => vec![],
            },
            Expr::Union(a, b) => {
                let mut v = self.eval(a, env)?;
                v.extend(self.eval(b, env)?);
                doc_order(v)?
            }
            Expr::Range(a, b) => {
                let mut lim = vec![];
                for x in [a, b] {
                    match zero_or_one(self.eval(x, env)?, "to")? {
                        Some(i) => lim.push(numeric(i)?.dec()?.to_i64().ok_or("Bereich zu groß")?),
                        None => return Ok(vec![]),
                    }
                }
                if lim[1].saturating_sub(lim[0]) > 100_000 {
                    return Err("Bereich zu groß".into());
                }
                (lim[0]..=lim[1]).map(|i| Item::Num(Num::Int(i.into()))).collect()
            }
            Expr::If(c, a, b) => self.eval(if self.test(c, env)? { a } else { b }, env)?,
            Expr::For(b, body) => {
                let mut out = vec![];
                self.each(b, env, &mut |env| {
                    out.extend(self.eval(body, env)?);
                    Ok(true)
                })?;
                out
            }
            Expr::Quant(every, b, body) => {
                let done = self.each(b, env, &mut |env| Ok(self.test(body, env)? == *every))?;
                vec![Item::Bool(done == *every)]
            }
            Expr::Path(root, steps) => {
                // Kommt ein Elementname im Dokument nicht vor, ist der Pfad leer.
                let missing = |s: &Step| {
                    matches!(s, Step::Axis(Axis::Child | Axis::Descendant, Test::Name(_, Some(n)), _)
                        if !self.index.contains_key(n.as_str()))
                };
                if steps.iter().any(missing) {
                    return Ok(vec![]);
                }
                let mut cur: Seq = if *root {
                    vec![Item::Node(Node::Tree(self.root))]
                } else {
                    env.item.clone().into_iter().collect()
                };
                for (k, s) in steps.iter().enumerate() {
                    // Der erste Schritt behält Position und Größe des äußeren Kontexts.
                    if k == 0 && !*root && let Step::Expr(e) = s {
                        cur = self.eval(e, env)?;
                        continue;
                    }
                    cur = self.step(cur, s, &env.vars)?;
                }
                cur
            }
            Expr::Filter(e, preds) => {
                let mut v = self.eval(e, env)?;
                for p in preds {
                    v = self.filter(v, p, &env.vars)?;
                }
                v
            }
            Expr::Call(n, args) => self.call(n, args, env)?,
            Expr::Cast(castable, e, ty, opt) => {
                let v = self.eval(e, env)?;
                let r = match (v.len(), opt) {
                    (0, true) => Ok(vec![]),
                    (1, _) => cast(v.into_iter().next().unwrap(), ty).map(|i| vec![i]),
                    _ => Err(format!("genau ein Wert für {ty} erwartet")),
                };
                if *castable { vec![Item::Bool(r.is_ok())] } else { r? }
            }
        })
    }

    /// Ruft `f` je Kombination auf, bis sie `false` liefert. Ergebnis: alle durchlaufen?
    fn each(
        &self,
        b: &[(String, Expr)],
        env: &Env<'a>,
        f: &mut dyn FnMut(&Env<'a>) -> Res<bool>,
    ) -> Res<bool> {
        let Some(((n, e), rest)) = b.split_first() else { return f(env) };
        for i in self.eval(e, env)? {
            let inner = Env { vars: bind(&env.vars, n, Ok(vec![i])), ..env.clone() };
            if !self.each(rest, &inner, f)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn filter(&self, v: Seq<'a>, p: &Expr, vars: &Vars<'a>) -> Res<Seq<'a>> {
        let size = v.len();
        let mut out = vec![];
        let mut env = Env { item: None, pos: 0, size, vars: vars.clone() };
        for (k, i) in v.into_iter().enumerate() {
            env.item = Some(i.clone());
            env.pos = k + 1;
            let keep = match p {
                Expr::And(..) | Expr::Or(..) => self.test(p, &env)?,
                _ => match self.eval(p, &env)?.as_slice() {
                    [Item::Num(n)] => n.f64() == (k + 1) as f64,
                    r => ebv(r)?,
                },
            };
            if keep {
                out.push(i);
            }
        }
        Ok(out)
    }

    fn step(&self, cur: Seq<'a>, s: &Step, vars: &Vars<'a>) -> Res<Seq<'a>> {
        let size = cur.len();
        let mut out = vec![];
        for (k, i) in cur.into_iter().enumerate() {
            match s {
                Step::Expr(e) => {
                    out.extend(self.eval(e, &Env { item: Some(i), pos: k + 1, size, vars: vars.clone() })?)
                }
                Step::Axis(axis, test, preds) => {
                    let Item::Node(n) = i else { return Err("Pfadschritt auf einem Wert".into()) };
                    let mut v: Seq = vec![];
                    let mut visit = |c| {
                        if matches(c, test, *axis) {
                            v.push(Item::Node(c));
                        }
                    };
                    match (axis, test, n) {
                        (Axis::Descendant, Test::Name(_, Some(name)), Node::Tree(t)) if t.is_root() => {
                            self.index.get(name.as_str()).into_iter().flatten().for_each(|c| visit(Node::Tree(*c)));
                        }
                        (Axis::Child, Test::Name(_, Some(name)), Node::Tree(t))
                            if self.index.get(name.as_str()).is_none_or(|v| v.len() <= 8) =>
                        {
                            // Seltene Namen: Kandidaten prüfen statt alle Kinder abzulaufen
                            let all = self.index.get(name.as_str()).into_iter().flatten();
                            all.filter(|c| c.parent() == Some(t)).for_each(|c| visit(Node::Tree(*c)));
                        }
                        _ => walk(n, *axis, &mut visit),
                    }
                    for p in preds {
                        v = self.filter(v, p, vars)?;
                    }
                    out.extend(v);
                }
            }
        }
        if out.iter().any(|i| matches!(i, Item::Node(_))) { doc_order(out) } else { Ok(out) }
    }

    fn regex(&self, p: &str, flags: &str) -> Res<Rc<Regex>> {
        let key = if flags.is_empty() { p.to_string() } else { format!("(?{flags}){p}") };
        if let Some(r) = self.regexes.borrow().get(&key) {
            return Ok(r.clone());
        }
        let r = Rc::new(Regex::new(&key).map_err(|e| format!("Regulärer Ausdruck: {e}"))?);
        self.regexes.borrow_mut().insert(key, r.clone());
        Ok(r)
    }

    fn call(&self, name: &str, args: &[Expr], env: &Env<'a>) -> Res<Seq<'a>> {
        if let Some(f) = self.functions.get(name) {
            return self.call_user(name, f, args, env);
        }
        // Argument als Zeichenkette; ohne Argument der Kontext
        let s = |i: usize| -> Res<String> {
            let v = match args.get(i) {
                Some(e) => self.eval(e, env)?,
                None if i == 0 => vec![env.item.clone().ok_or("kein Kontext")?],
                None => return Err(format!("{name}(): Argument {} fehlt", i + 1)),
            };
            Ok(zero_or_one(v, &format!("{name}()"))?.map_or(String::new(), |i| i.string()))
        };
        let seq = |i: usize| -> Res<Seq<'a>> {
            self.eval(args.get(i).ok_or_else(|| format!("{name}(): Argument {} fehlt", i + 1))?, env)
        };
        let num = |i: usize| -> Res<Option<Num>> {
            zero_or_one(seq(i)?, &format!("{name}()"))?.map(numeric).transpose()
        };
        let b = |v: bool| Ok(vec![Item::Bool(v)]);
        match name {
            "true" => b(true),
            "false" => b(false),
            "not" => b(!self.test(args.first().ok_or("not(): Argument fehlt")?, env)?),
            "boolean" => b(self.test(args.first().ok_or("boolean(): Argument fehlt")?, env)?),
            "exists" => b(!seq(0)?.is_empty()),
            "empty" => b(seq(0)?.is_empty()),
            "count" => Ok(int(seq(0)?.len())),
            "position" => Ok(int(env.pos)),
            "last" => Ok(int(env.size)),
            "string" => Ok(str_item(s(0)?)),
            "normalize-space" => Ok(str_item(s(0)?.split_ascii_whitespace().collect::<Vec<_>>().join(" "))),
            "string-length" => Ok(int(s(0)?.chars().count())),
            "upper-case" => Ok(str_item(s(0)?.to_uppercase())),
            "lower-case" => Ok(str_item(s(0)?.to_lowercase())),
            "contains" => b(s(0)?.contains(&s(1)?)),
            "starts-with" => b(s(0)?.starts_with(&s(1)?)),
            "ends-with" => b(s(0)?.ends_with(&s(1)?)),
            "substring-after" => {
                let (a, t) = (s(0)?, s(1)?);
                Ok(str_item(a.split_once(&t).map_or("", |x| x.1)))
            }
            "substring-before" => {
                let (a, t) = (s(0)?, s(1)?);
                Ok(str_item(a.split_once(&t).map_or("", |x| x.0)))
            }
            "concat" => {
                let mut o = String::new();
                for i in 0..args.len() {
                    o += &s(i)?;
                }
                Ok(str_item(o))
            }
            "substring" => {
                let a = round_f64(num(1)?.ok_or("substring(): Start fehlt")?.f64());
                let end = match args.len() {
                    3 => a + round_f64(num(2)?.ok_or("substring(): Länge fehlt")?.f64()),
                    _ => f64::INFINITY,
                };
                let t: String = s(0)?
                    .chars()
                    .enumerate()
                    .filter(|(k, _)| (*k + 1) as f64 >= a && ((*k + 1) as f64) < end)
                    .map(|x| x.1)
                    .collect();
                Ok(str_item(t))
            }
            "translate" => {
                let (from, to): (Vec<char>, Vec<char>) = (s(1)?.chars().collect(), s(2)?.chars().collect());
                let t: String = s(0)?
                    .chars()
                    .filter_map(|c| match from.iter().position(|f| *f == c) {
                        Some(i) => to.get(i).copied(),
                        None => Some(c),
                    })
                    .collect();
                Ok(str_item(t))
            }
            "matches" => {
                let flags = if args.len() > 2 { s(2)? } else { String::new() };
                b(self.regex(&s(1)?, &flags)?.is_match(&s(0)?))
            }
            "replace" => Ok(str_item(self.regex(&s(1)?, "")?.replace_all(&s(0)?, s(2)?.as_str()).into_owned())),
            "tokenize" => {
                let t = s(0)?;
                if t.is_empty() {
                    return Ok(vec![]);
                }
                Ok(self.regex(&s(1)?, "")?.split(&t).map(|x| Item::Str(x.into())).collect())
            }
            "string-join" => {
                let v: Vec<String> = seq(0)?.iter().map(|i| i.string()).collect();
                Ok(str_item(v.join(&if args.len() > 1 { s(1)? } else { String::new() })))
            }
            "string-to-codepoints" => {
                Ok(s(0)?.chars().map(|c| Item::Num(Num::Int((c as u32).into()))).collect())
            }
            "codepoints-to-string" => {
                let mut o = String::new();
                for i in atoms(seq(0)?) {
                    o.extend(numeric(i)?.dec()?.to_u32().and_then(char::from_u32));
                }
                Ok(str_item(o))
            }
            "reverse" => Ok(seq(0)?.into_iter().rev().collect()),
            "distinct-values" => {
                let mut o: Seq = vec![];
                for i in atoms(seq(0)?) {
                    if !o.iter().any(|x| compare(Op::Eq, x, &i) == Ok(true)) {
                        o.push(i);
                    }
                }
                Ok(o)
            }
            "sum" => {
                let mut t = Num::Int(BigInt::zero());
                for i in atoms(seq(0)?) {
                    t = arith(Ar::Add, t, numeric(i)?)?;
                }
                Ok(vec![Item::Num(t)])
            }
            "min" | "max" => {
                let mut best: Option<Num> = None;
                for i in atoms(seq(0)?) {
                    let n = numeric(i)?;
                    let want = if name == "min" { Ordering::Less } else { Ordering::Greater };
                    if best.as_ref().is_none_or(|b| n.cmp(b) == Some(want)) {
                        best = Some(n);
                    }
                }
                Ok(best.map(Item::Num).into_iter().collect())
            }
            "number" => {
                let v = match args.first() {
                    Some(e) => self.eval(e, env)?,
                    None => env.item.clone().into_iter().collect(),
                };
                let f = zero_or_one(v, "number()")?
                    .and_then(|i| match cast(i, "xs:double") {
                        Ok(Item::Num(n)) => Some(n.f64()),
                        _ => None,
                    })
                    .unwrap_or(f64::NAN);
                Ok(vec![Item::Num(Num::Dbl(f))])
            }
            "abs" | "round" | "floor" | "ceiling" => {
                let Some(n) = num(0)? else { return Ok(vec![]) };
                let digits = if args.len() > 1 {
                    num(1)?.and_then(|n| n.dec().ok()).and_then(|d| d.to_i64()).unwrap_or(0)
                } else {
                    0
                };
                let dec = |d: BigDecimal| match name {
                    "abs" => d.abs(),
                    "floor" => d.with_scale_round(0, RoundingMode::Floor),
                    "ceiling" => d.with_scale_round(0, RoundingMode::Ceiling),
                    // Halbe Werte Richtung +unendlich
                    _ if d.is_negative() => d.with_scale_round(digits, RoundingMode::HalfDown),
                    _ => d.with_scale_round(digits, RoundingMode::HalfUp),
                };
                Ok(vec![Item::Num(match n {
                    Num::Int(i) if digits >= 0 => Num::Int(if name == "abs" { i.abs() } else { i }),
                    Num::Int(i) => Num::Dec(dec(i.into())),
                    Num::Dec(d) => Num::Dec(dec(d)),
                    Num::Dbl(f) => Num::Dbl(match name {
                        "abs" => f.abs(),
                        "floor" => f.floor(),
                        "ceiling" => f.ceil(),
                        _ if digits == 0 => round_f64(f),
                        _ => Num::Dec(dec(Num::Dbl(f).dec()?)).f64(),
                    }),
                })])
            }
            "name" | "local-name" | "namespace-uri" => {
                let v = match args.first() {
                    Some(e) => self.eval(e, env)?,
                    None => env.item.clone().into_iter().collect(),
                };
                Ok(str_item(match v.first() {
                    Some(Item::Node(n)) if name == "name" => n.name(),
                    Some(Item::Node(n)) if name == "local-name" => n.local_name().to_string(),
                    Some(Item::Node(n)) => n.namespace().to_string(),
                    _ => String::new(),
                }))
            }
            "format-integer" => {
                let width = s(1)?.chars().filter(|c| c.is_ascii_digit()).count();
                let n = num(0)?.map_or(String::new(), |n| n.string());
                Ok(str_item(format!("{n:0>width$}")))
            }
            _ if name.starts_with("xs:") => {
                Ok(zero_or_one(seq(0)?, name)?.map(|i| cast(i, name)).transpose()?.into_iter().collect())
            }
            _ => Err(format!("Funktion {name}() nicht unterstützt")),
        }
    }

    fn call_user(&self, name: &str, f: &Function, args: &[Expr], env: &Env<'a>) -> Res<Seq<'a>> {
        if args.len() != f.params.len() {
            return Err(format!("{name}(): falsche Zahl von Argumenten"));
        }
        // Rekursive Prüfziffernfunktionen laufen über Zeichen aus der Rechnung.
        if self.depth.get() > 200 {
            return Err(format!("{name}(): Rekursion zu tief"));
        }
        let mut vars = None;
        for ((p, ty), a) in f.params.iter().zip(args) {
            vars = bind(&vars, p, Ok(convert(self.eval(a, env)?, ty)?));
        }
        self.depth.set(self.depth.get() + 1);
        let r = self.run(&f.body, vars);
        self.depth.set(self.depth.get() - 1);
        convert(r?, &f.result)
    }

    fn run(&self, body: &[Instr], mut vars: Vars<'a>) -> Res<Seq<'a>> {
        let mut out = vec![];
        for i in body {
            let env = Env { item: None, pos: 0, size: 0, vars: vars.clone() };
            match i {
                Instr::Var(n, e) => vars = bind(&vars, n, self.eval(e, &env)),
                Instr::VarBody(n, body, ty) => {
                    let v = self.run(body, vars.clone()).and_then(|v| match ty {
                        Some(_) => convert(v, ty),
                        None => Ok(vec![Item::Untyped(v.iter().map(|i| i.string()).collect::<String>().into())]),
                    });
                    vars = bind(&vars, n, v);
                }
                Instr::Sequence(e) => out.extend(self.eval(e, &env)?),
                Instr::Choose(branches) => {
                    for (c, body) in branches {
                        if c.as_ref().map_or(Ok(true), |c| self.test(c, &env))? {
                            out.extend(self.run(body, vars.clone())?);
                            break;
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

fn atoms(s: Seq) -> Seq {
    s.into_iter().map(Item::atomize).collect()
}

fn doc_order(v: Seq) -> Res<Seq> {
    let mut n: Vec<Node> = vec![];
    for i in v {
        match i {
            Item::Node(x) => n.push(x),
            _ => return Err("Knoten und Werte gemischt".into()),
        }
    }
    if !n.is_sorted_by(|a, b| a.key() < b.key()) {
        n.sort_by_key(|x| x.key());
        n.dedup_by_key(|x| x.key());
    }
    Ok(n.into_iter().map(Item::Node).collect())
}

fn matches(n: Node, t: &Test, axis: Axis) -> bool {
    match t {
        Test::AnyNode => true,
        Test::Text => matches!(n, Node::Tree(n) if n.is_text()),
        Test::Comment => matches!(n, Node::Tree(n) if n.is_comment()),
        Test::Name(ns, local) => {
            let principal = match n {
                Node::Tree(n) => n.is_element(),
                Node::Attr(..) => matches!(axis, Axis::Attribute | Axis::SelfAxis),
            };
            principal
                && local.as_ref().is_none_or(|l| l == n.local_name())
                && ns.as_ref().is_none_or(|u| u == n.namespace())
        }
    }
}

/// Besucht die Knoten einer Achse in Achsenreihenfolge.
fn walk<'a>(n: Node<'a>, axis: Axis, f: &mut dyn FnMut(Node<'a>)) {
    let t = match n {
        Node::Tree(t) => t,
        Node::Attr(e, _) => {
            match axis {
                Axis::SelfAxis | Axis::DescendantOrSelf => f(n),
                Axis::Parent => f(Node::Tree(e)),
                Axis::Ancestor => e.ancestors().for_each(|x| f(Node::Tree(x))),
                Axis::AncestorOrSelf => {
                    f(n);
                    e.ancestors().for_each(|x| f(Node::Tree(x)));
                }
                _ => {}
            }
            return;
        }
    };
    if axis == Axis::Attribute {
        return (0..t.attributes().len()).for_each(|i| f(Node::Attr(t, i)));
    }
    let f = &mut |x: XNode<'a>| f(Node::Tree(x));
    match axis {
        Axis::Child => t.children().for_each(f),
        Axis::SelfAxis => f(t),
        Axis::Parent => t.parent().into_iter().for_each(f),
        Axis::Ancestor => t.ancestors().skip(1).for_each(f),
        Axis::AncestorOrSelf => t.ancestors().for_each(f),
        Axis::Descendant => t.descendants().skip(1).for_each(f),
        Axis::DescendantOrSelf => t.descendants().for_each(f),
        Axis::FollowingSibling => t.next_siblings().skip(1).for_each(f),
        Axis::PrecedingSibling => t.prev_siblings().skip(1).for_each(f),
        Axis::Following => {
            let last = t.descendants().last().unwrap_or(t).id().get();
            t.document().descendants().filter(|x| x.id().get() > last).for_each(f)
        }
        Axis::Preceding => {
            let anc: Vec<_> = t.ancestors().collect();
            let mut v: Vec<_> =
                t.document().descendants().take_while(|x| x.id().get() < t.id().get()).filter(|x| !anc.contains(x)).collect();
            v.reverse();
            v.into_iter().for_each(f)
        }
        Axis::Attribute => unreachable!(),
    }
}

fn round_f64(f: f64) -> f64 {
    if f.is_finite() && f.fract() != 0.0 { (f + 0.5).floor() } else { f }
}

fn arith(op: Ar, a: Num, b: Num) -> Res<Num> {
    if matches!(a, Num::Dbl(_)) || matches!(b, Num::Dbl(_)) {
        let (x, y) = (a.f64(), b.f64());
        return Ok(Num::Dbl(match op {
            Ar::Add => x + y,
            Ar::Sub => x - y,
            Ar::Mul => x * y,
            Ar::Div => x / y,
            Ar::Mod => x % y,
            Ar::IDiv if y == 0.0 => return Err("Division durch null".into()),
            Ar::IDiv => (x / y).trunc(),
        }));
    }
    if let (Num::Int(x), Num::Int(y)) = (&a, &b) {
        match op {
            Ar::Add => return Ok(Num::Int(x + y)),
            Ar::Sub => return Ok(Num::Int(x - y)),
            Ar::Mul => return Ok(Num::Int(x * y)),
            Ar::Mod | Ar::IDiv if y.is_zero() => return Err("Division durch null".into()),
            Ar::Mod => return Ok(Num::Int(x % y)),
            Ar::IDiv => return Ok(Num::Int(x / y)),
            Ar::Div => {}
        }
    }
    let (x, y) = (a.dec()?, b.dec()?);
    if matches!(op, Ar::Div | Ar::IDiv | Ar::Mod) && y.is_zero() {
        return Err("Division durch null".into());
    }
    Ok(match op {
        Ar::Add => Num::Dec(x + y),
        Ar::Sub => Num::Dec(x - y),
        Ar::Mul => Num::Dec(x * y),
        Ar::Mod => Num::Dec(x % y),
        Ar::Div => Num::Dec((x / y).with_scale_round(20, RoundingMode::HalfEven)),
        Ar::IDiv => Num::Int((x / y).with_scale_round(0, RoundingMode::Down).into_bigint_and_scale().0),
    })
}

/// Allgemeiner Vergleich (`=`, `<` …) zweier Einzelwerte mit Anpassung untypisierter Werte
fn general(op: Op, a: &Item, b: &Item) -> Res<bool> {
    let adapt = |u: &Item<'_>, other: &Item<'_>| -> Res<Option<&'static str>> {
        Ok(match (u, other) {
            (Item::Untyped(_), Item::Num(_)) => Some("xs:double"),
            (Item::Untyped(_), Item::Bool(_)) => Some("xs:boolean"),
            (Item::Untyped(_), Item::Date(_)) => Some("xs:date"),
            _ => None,
        })
    };
    let x = match adapt(a, b)? {
        Some(t) => cast(a.clone(), t)?,
        None => a.clone(),
    };
    let y = match adapt(b, a)? {
        Some(t) => cast(b.clone(), t)?,
        None => b.clone(),
    };
    compare(op, &x, &y)
}

fn compare(op: Op, a: &Item, b: &Item) -> Res<bool> {
    use Item::*;
    let o = match (a, b) {
        (Str(x) | Untyped(x), Str(y) | Untyped(y)) => Some(x.cmp(y)),
        (Num(x), Num(y)) => x.cmp(y),
        (Bool(x), Bool(y)) => Some(x.cmp(y)),
        (Date(x), Date(y)) => Some(x.cmp(y)),
        _ => {
            return Err(format!(
                "„{}“ und „{}“ sind nicht vergleichbar",
                shorten(&a.string()),
                shorten(&b.string())
            ));
        }
    };
    Ok(match op {
        Op::Eq => o == Some(Ordering::Equal),
        Op::Ne => o != Some(Ordering::Equal),
        Op::Lt => o == Some(Ordering::Less),
        Op::Gt => o == Some(Ordering::Greater),
        Op::Le => matches!(o, Some(Ordering::Less | Ordering::Equal)),
        Op::Ge => matches!(o, Some(Ordering::Greater | Ordering::Equal)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(x: &str) -> String {
        let doc = roxmltree::Document::parse(
            "<a xmlns:p='urn:p'><b n='1'>10.10</b><b n='2'>20.20</b><c><b>x</b></c><p:d>false</p:d></a>",
        )
        .unwrap();
        let ns = Namespaces::from([("p".into(), "urn:p".into())]);
        let f = HashMap::new();
        let ev = Evaluator::new(doc.root(), &f, &[]);
        let r = parse(x, &ns).and_then(|e| ev.eval(&e, &Env::new(Node::Tree(doc.root_element()), None)));
        match r {
            Ok(v) => v.iter().map(|i| i.string()).collect::<Vec<_>>().join("|"),
            Err(e) => format!("ERR {e}"),
        }
    }

    #[test]
    fn expressions() {
        for (x, want) in [
            ("1 + 2 * 3", "7"),
            ("round(-2.5)", "-2"),
            ("round(2.5)", "3"),
            ("round(2.345 * 100) div 100", "2.35"),
            ("sum(b/xs:decimal(.))", "30.3"),
            ("sum(b)", "30.299999999999997"),
            ("b[2]", "20.20"),
            ("b[@n = 1]", "10.10"),
            ("//b[1]", "10.10|x"),
            ("(//b)[last()]", "x"),
            ("count(//b)", "3"),
            ("p:d = false()", "true"),
            ("c/b/../../b[1]/@n", "1"),
            ("every $x in b satisfies xs:decimal($x) > 5", "true"),
            ("some $x in b, $y in b satisfies $x != $y", "true"),
            ("for $i in 1 to 3 return $i * $i", "1|4|9"),
            ("if (b) then 'j' else 'n'", "j"),
            ("substring('12345', 0, 3)", "12"),
            ("substring('12345', 2)", "2345"),
            ("'abc' castable as xs:integer", "false"),
            ("7 idiv 2, 7 mod 4", "3|3"),
            ("tokenize('a b', '\\s')", "a|b"),
            ("c/b/preceding::b/@n", "1|2"),
            ("(b | c)/name()", "b|b|c"),
            ("string-length(substring-after('1.234', '.')) <= 2", "false"),
            ("true() or xs:decimal('x') = 1", "true"),
            ("xs:decimal('x') = 1 or true()", "true"),
            ("xs:integer('123456789012345678901234567890') mod 97", "52"),
            ("(: Kommentar :) 'it''s'", "it's"),
            ("xs:date('2024-02-29') < xs:date('2024-03-01')", "true"),
            ("b/text()[. = '10.10']/parent::node()/@n", "1"),
        ] {
            assert_eq!(eval(x), want, "{x}");
        }
        assert!(eval("xs:decimal('1e5')").starts_with("ERR"));
        assert!(eval("xs:date('2023-02-29')").starts_with("ERR"));
        assert!(eval("normalize-space(b)").starts_with("ERR"));
    }
}
