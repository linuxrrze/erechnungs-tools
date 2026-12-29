//! Lädt Schematron-Dateien (queryBinding xslt2) und wendet sie auf ein XML-Dokument an.

use crate::xpath::{self, Env, Evaluator, Expr, Function, Instr, Namespaces, Node, Res, XNode};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub struct Schema {
    ns: Namespaces,
    functions: HashMap<String, Function>,
    lets: Vec<(String, Expr)>,
    patterns: Vec<Vec<Rule>>,
}

struct Rule {
    context: Expr,
    lets: Vec<(String, Expr)>,
    checks: Vec<Check>,
}

struct Check {
    id: String,
    flag: Option<String>,
    test: Expr,
    /// `report` meldet, wenn die Bedingung zutrifft; `assert`, wenn sie nicht zutrifft.
    report: bool,
    text: Vec<Text>,
}

enum Text {
    Lit(String),
    Value(Expr),
    Name,
}

/// So viele Fundstellen werden je Regel höchstens ermittelt.
pub const MAX_LOCATIONS: usize = 100;

pub struct Failure {
    pub id: String,
    pub flag: Option<String>,
    pub report: bool,
    pub text: String,
    /// Fehlt, wenn dieselbe Regel schon sehr oft angeschlagen hat.
    pub location: Option<String>,
    /// Die Regel ließ sich nicht auswerten (z. B. Text statt Zahl).
    pub error: Option<String>,
}

/// Ergebnis einer einzelnen Prüfung, auch wenn sie nichts beanstandet hat
pub struct Outcome {
    pub id: String,
    pub flag: Option<String>,
    pub report: bool,
    /// Text der Regel; eingesetzte Werte erscheinen als `…`
    pub text: String,
    /// So viele Stellen der Rechnung wurden geprüft; 0: Die Regel betrifft nichts in dieser Rechnung.
    pub tested: usize,
    pub failed: usize,
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is(n: &XNode, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

impl Schema {
    /// `include` liefert den Inhalt der per `<include href>` eingebundenen Dateien.
    pub fn parse(src: &str, include: &dyn Fn(&str) -> Option<&'static str>) -> Res<Schema> {
        let mut s = Schema { ns: Default::default(), functions: Default::default(), lets: vec![], patterns: vec![] };
        let doc = roxmltree::Document::parse(src).map_err(|e| e.to_string())?;
        for n in doc.root_element().children().filter(|n| is(n, "ns")) {
            s.ns.insert(attr(&n, "prefix")?.into(), attr(&n, "uri")?.into());
        }
        s.load(doc.root_element(), include)?;
        Ok(s)
    }

    fn load(&mut self, root: XNode, include: &dyn Fn(&str) -> Option<&'static str>) -> Res<()> {
        for n in root.children().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "let" => self.lets.push(self.let_(&n)?),
                "function" => {
                    let f = Function {
                        params: n
                            .children()
                            .filter(|c| is(c, "param"))
                            .map(|c| Ok((attr(&c, "name")?.to_string(), c.attribute("as").map(String::from))))
                            .collect::<Res<_>>()?,
                        body: self.instructions(&n)?,
                        result: n.attribute("as").map(String::from),
                    };
                    self.functions.insert(attr(&n, "name")?.to_string(), f);
                }
                "include" => {
                    let href = attr(&n, "href")?;
                    let src = include(href).ok_or_else(|| format!("{href} fehlt"))?;
                    let doc = roxmltree::Document::parse(src).map_err(|e| e.to_string())?;
                    self.pattern(&doc.root_element())?;
                }
                "pattern" => self.pattern(&n)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn expr(&self, src: &str) -> Res<Expr> {
        xpath::parse(src, &self.ns)
    }

    fn let_(&self, n: &XNode) -> Res<(String, Expr)> {
        Ok((attr(n, "name")?.to_string(), self.expr(attr(n, "value")?)?))
    }

    fn instructions(&self, n: &XNode) -> Res<Vec<Instr>> {
        let mut v = vec![];
        for c in n.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "param" => {}
                "variable" if c.children().any(|x| x.is_element()) => v.push(Instr::VarBody(
                    attr(&c, "name")?.to_string(),
                    self.instructions(&c)?,
                    c.attribute("as").map(String::from),
                )),
                "variable" => v.push(Instr::Var(
                    attr(&c, "name")?.to_string(),
                    match c.attribute("select") {
                        Some(x) => self.expr(x)?,
                        None => Expr::Str(c.text().unwrap_or("").into()),
                    },
                )),
                "sequence" | "value-of" => v.push(Instr::Sequence(self.expr(attr(&c, "select")?)?)),
                "choose" => {
                    let mut b = vec![];
                    for w in c.children().filter(|w| w.is_element()) {
                        let test = w.attribute("test").map(|t| self.expr(t)).transpose()?;
                        b.push((test, self.instructions(&w)?));
                    }
                    v.push(Instr::Choose(b));
                }
                "if" => v.push(Instr::Choose(vec![(Some(self.expr(attr(&c, "test")?)?), self.instructions(&c)?)])),
                x => return Err(format!("xsl:{x} nicht unterstützt")),
            }
        }
        Ok(v)
    }

    fn pattern(&mut self, p: &XNode) -> Res<()> {
        let mut rules = vec![];
        for n in p.children().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "let" => self.lets.push(self.let_(&n)?),
                "rule" => {
                    let mut r =
                        Rule { context: self.expr(attr(&n, "context")?)?.into_pattern(), lets: vec![], checks: vec![] };
                    for c in n.children().filter(|c| c.is_element()) {
                        match c.tag_name().name() {
                            "let" => r.lets.push(self.let_(&c)?),
                            k @ ("assert" | "report") => {
                                let text = c
                                    .children()
                                    .filter_map(|t| match t.tag_name().name() {
                                        _ if t.is_text() => Some(Ok(Text::Lit(t.text()?.to_string()))),
                                        "value-of" => Some(attr(&t, "select").and_then(|s| self.expr(s)).map(Text::Value)),
                                        "name" => Some(Ok(Text::Name)),
                                        _ => None,
                                    })
                                    .collect::<Res<_>>()?;
                                r.checks.push(Check {
                                    id: c.attribute("id").unwrap_or("").to_string(),
                                    flag: c.attribute("flag").or(n.attribute("flag")).map(String::from),
                                    test: self.expr(attr(&c, "test")?)?,
                                    report: k == "report",
                                    text,
                                });
                            }
                            x => return Err(format!("Schematron-Element {x} nicht unterstützt")),
                        }
                    }
                    rules.push(r);
                }
                _ => {}
            }
        }
        self.patterns.push(rules);
        Ok(())
    }

    pub fn check_count(&self) -> usize {
        self.patterns.iter().flatten().map(|r| r.checks.len()).sum()
    }

    /// `root`: Dokumentknoten der Rechnung
    pub fn validate(&self, root: XNode) -> Vec<Failure> {
        self.validate_timed(root, &mut |_, _| {}).0
    }

    /// Wie `validate`, liefert auch das Ergebnis jeder einzelnen Prüfung und meldet die Laufzeit je Regel
    /// (Kennung der ersten Prüfung).
    pub fn validate_timed<'a>(&self, root: XNode<'a>, timing: &mut dyn FnMut(&str, Duration)) -> (Vec<Failure>, Vec<Outcome>) {
        let ev = Evaluator::new(root, &self.functions, &self.lets);
        let doc_env = Env::new(Node::Tree(root), None);
        let mut out = vec![];
        let mut outcomes = vec![];
        for p in &self.patterns {
            // Je Muster gilt für einen Knoten nur die erste passende Regel.
            let mut seen = HashSet::new();
            for r in p {
                let start = Instant::now();
                let first = outcomes.len();
                outcomes.extend(r.checks.iter().map(|c| Outcome {
                    id: c.id.clone(),
                    flag: c.flag.clone(),
                    report: c.report,
                    text: squeeze(&c.text.iter().map(|t| if let Text::Lit(s) = t { s } else { "…" }).collect::<String>()),
                    tested: 0,
                    failed: 0,
                }));
                let nodes = match ev.eval(&r.context, &doc_env) {
                    Ok(n) => n,
                    Err(e) => {
                        for o in &mut outcomes[first..] {
                            (o.tested, o.failed) = (1, 1);
                        }
                        out.push(Failure {
                            id: r.checks.first().map_or(String::new(), |c| c.id.clone()),
                            flag: None,
                            report: false,
                            text: "Der Kontext der Regel ist nicht auswertbar.".into(),
                            location: Some("/".into()),
                            error: Some(e),
                        });
                        continue;
                    }
                };
                                for i in nodes {
                    let xpath::Item::Node(n) = i else { continue };
                    if !seen.insert(n.key()) {
                        continue;
                    }
                    let mut env = Env::new(n, None);
                    for (name, e) in &r.lets {
                        env.vars = xpath::bind(&env.vars, name, ev.eval(e, &env));
                    }
                    for (c, hits) in r.checks.iter().zip(&mut outcomes[first..]) {
                        hits.tested += 1;
                        let error = match ev.test(&c.test, &env) {
                            Ok(b) if b != c.report => continue,
                            Ok(_) => None,
                            Err(e) => Some(e),
                        };
                        hits.failed += 1;
                        let mut text = String::new();
                        for t in &c.text {
                            match t {
                                Text::Lit(s) => text += s,
                                Text::Name => text += &n.name(),
                                Text::Value(e) => {
                                    let v = ev.eval(e, &env).unwrap_or_default();
                                    text += &v.iter().map(|i| i.string()).collect::<Vec<_>>().join(" ");
                                }
                            }
                        }
                        out.push(Failure {
                            id: c.id.clone(),
                            flag: c.flag.clone(),
                            report: c.report,
                            text: squeeze(&text),
                            location: (hits.failed <= MAX_LOCATIONS).then(|| location(&n)),
                            error,
                        });
                    }
                }
                timing(r.checks.first().map_or("", |c| &c.id), start.elapsed());
            }
        }
        (out, outcomes)
    }
}

fn attr<'a>(n: &XNode<'a>, name: &str) -> Res<&'a str> {
    n.attribute(name).ok_or_else(|| format!("Attribut {name} fehlt an {}", n.tag_name().name()))
}

/// Lesbarer Pfad zu einem Knoten, z. B. `/Invoice/cac:InvoiceLine[2]/cbc:ID`
pub fn location(n: &Node) -> String {
    let (el, tail) = match n {
        Node::Tree(t) if t.is_root() => return "/".into(),
        Node::Tree(t) if t.is_text() => (t.parent(), "/text()".to_string()),
        Node::Tree(t) => (Some(*t), String::new()),
        Node::Attr(e, _) => (Some(*e), format!("/@{}", n.name())),
    };
    let mut parts: Vec<String> = el
        .into_iter()
        .flat_map(|e| e.ancestors())
        .filter(|e| e.is_element())
        .map(|e| {
            let same = |x: &XNode| x.is_element() && x.tag_name() == e.tag_name();
            let before = e.prev_siblings().skip(1).filter(same).count();
            let more = before > 0 || e.next_siblings().skip(1).any(|x| same(&x));
            let name = Node::Tree(e).name();
            if more { format!("{name}[{}]", before + 1) } else { name }
        })
        .collect();
    parts.reverse();
    format!("/{}{tail}", parts.join("/"))
}
