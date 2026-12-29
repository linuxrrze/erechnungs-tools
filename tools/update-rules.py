#!/usr/bin/env python3
"""Baut rules/ aus den offiziellen Regelwerken neu auf.

Aufruf:  python3 tools/update-rules.py [ARBEITSVERZEICHNIS]

Lädt die Quellen (git, HTTPS) in das Arbeitsverzeichnis und schreibt:
  rules/sch/   Schematron (CEN, KoSIT, Peppol unverändert; Factur-X aus dem XSLT zurückgewandelt)
  rules/xsd/   XML-Schemas
  rules/scenarios.xml, rules/VERSIONS.txt
Danach `cargo test` ausführen.
"""
import json, re, shutil, subprocess, sys, tempfile, urllib.request, zipfile
import xml.etree.ElementTree as ET
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "rules"
WORK = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(tempfile.mkdtemp(prefix="erechnung-rules-"))
XSL = "{http://www.w3.org/1999/XSL/Transform}"
SVRL = "{http://purl.oclc.org/dsdl/svrl}"
versions = []


def clone(repo):
    d = WORK / repo.split("/")[1]
    if not d.exists():
        subprocess.run(["git", "clone", "-q", "--depth", "1", f"https://github.com/{repo}", str(d)], check=True)
    rev = subprocess.run(["git", "-C", str(d), "log", "-1", "--format=%h (%cs)"], check=True, capture_output=True, text=True)
    versions.append(f"{repo}: {rev.stdout.strip()}")
    return d


def release(repo):
    """Entpackt das ZIP des neuesten Release."""
    api = f"https://api.github.com/repos/{repo}/releases/latest"
    info = json.load(urllib.request.urlopen(api))
    d = WORK / "release" / repo.split("/")[1]
    if not d.exists():
        url = next(a["browser_download_url"] for a in info["assets"] if a["name"].endswith(".zip"))
        unzip(url, d)
    versions.append(f"{repo}: {info['tag_name']}")
    return d


def unzip(url, d):
    d.mkdir(parents=True)
    f = d.with_suffix(".zip")
    urllib.request.urlretrieve(url, f)
    with zipfile.ZipFile(f) as z:
        z.extractall(d)


def copy(src, dst):
    dst = OUT / dst
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dst)


def xslt_to_sch(xslt, codedb, dst):
    """Factur-X liefert nur kompiliertes ISO-Schematron. Das Skelett ist regelmäßig genug,
    um Regeln, Variablen und Prüfausdrücke verlustfrei zurückzugewinnen."""
    ns = {}
    for _, (p, u) in ET.iterparse(xslt, events=["start-ns"]):
        ns.setdefault(p, u)
    root = ET.parse(xslt).getroot()
    lists = {c.get("id"): [e.get("value") for e in c.iter() if e.get("value") is not None]
             for c in ET.parse(codedb).getroot().iter() if c.get("id") is not None}
    used = set()

    def expr(s):
        def sub(m):
            used.add(m[1])
            return f"{m[2]} = $cl{m[1]}"
        # Codelisten: document('…')/codedb/cl[@id=N]/enumeration[@value=$x]  ->  $x = $clN
        s = re.sub(r"document\('[^']*'\)/codedb/cl\[@id=(\d+)\]/enumeration\[@value=(\$\w+)\]", sub, s)
        assert "document(" not in s, s
        return s

    def text(e):
        out = []
        for c in e.iter(SVRL + "text"):
            out.append("".join(c.itertext()))
        return escape(" ".join(" ".join(out).split()))

    def attrs(e):
        r = {c.get("name"): (c.text or "").strip() for c in e if c.tag == XSL + "attribute"}
        return "".join(f" {k}={quoteattr(r[k])}" for k in ("id", "flag") if r.get(k))

    patterns, n = {}, 0
    for t in root.findall(XSL + "template"):
        if t.find(SVRL + "fired-rule") is None:
            continue
        body = []
        for c in t:
            if c.tag == XSL + "variable":
                body.append(f'<let name={quoteattr(c.get("name"))} value={quoteattr(expr(c.get("select")))}/>')
            elif c.tag == XSL + "choose":
                a = c.find(f".//{SVRL}failed-assert")
                body.append(f'<assert test={quoteattr(expr(c.find(XSL + "when").get("test")))}{attrs(a)}>{text(a)}</assert>')
                n += 1
            elif c.tag == XSL + "if":
                a = c.find(f".//{SVRL}successful-report")
                body.append(f'<report test={quoteattr(expr(c.get("test")))}{attrs(a)}>{text(a)}</report>')
                n += 1
        prio = -int(t.get("priority"))
        patterns.setdefault(t.get("mode"), []).append((prio, f'<rule context={quoteattr(t.get("match"))}>' + "".join(body) + "</rule>"))
    want = len(list(root.iter(SVRL + "failed-assert"))) + len(list(root.iter(SVRL + "successful-report")))
    assert n == want, (xslt, n, want)
    o = ['<?xml version="1.0" encoding="UTF-8"?>', f"<!-- Erzeugt aus {xslt.name} durch tools/update-rules.py -->",
         '<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt2">']
    o += [f'<ns prefix="{p}" uri="{ns[p]}"/>' for p in ("rsm", "ram", "udt", "qdt", "xs") if p in ns]
    for i in sorted(used, key=int):
        vals = ",".join("'" + v.replace("'", "''") + "'" for v in lists[i])
        o.append(f'<let name="cl{i}" value={quoteattr("(" + vals + ")")}/>')
    for p in patterns.values():
        o += ["<pattern>"] + [r for _, r in sorted(p, key=lambda x: x[0])] + ["</pattern>"]
    o.append("</schema>")
    dst = OUT / dst
    dst.write_text("\n".join(o), encoding="utf-8")


def main():
    shutil.rmtree(OUT, ignore_errors=True)
    (OUT / "sch").mkdir(parents=True)
    # CEN EN 16931 (EUPL 1.2)
    cen = clone("ConnectingEurope/eInvoicing-EN16931")
    for s in ("UBL", "CII"):
        copy(cen / s.lower() / "schematron/preprocessed" / f"EN16931-{s}-validation-preprocessed.sch", f"sch/EN16931-{s}.sch")
    # KoSIT XRechnung (Apache 2.0), enthält bereits die übernommenen Peppol-Regeln
    xr = release("itplr-kosit/xrechnung-schematron")
    for s in ("UBL", "CII"):
        copy(xr / "schematron" / s.lower() / f"XRechnung-{s}-validation.sch", f"sch/XRechnung-{s}.sch")
    copy(xr / "schematron/common.sch", "sch/common.sch")
    conf = release("itplr-kosit/validator-configuration-xrechnung")
    copy(conf / "scenarios.xml", "scenarios.xml")
    for f in (conf / "resources/cii/16b/xsd").glob("*.xsd"):
        copy(f, f"xsd/cii/{f.name}")
    ubl = conf / "resources/ubl/2.1/xsd"
    for f in ("CommonAggregateComponents", "CommonBasicComponents", "CommonExtensionComponents",
              "UnqualifiedDataTypes", "QualifiedDataTypes"):
        copy(ubl / f"common/UBL-{f}-2.1.xsd", f"xsd/ubl/{f}.xsd")
    copy(ubl / "common/CCTS_CCT_SchemaModule-2.1.xsd", "xsd/ubl/CCTS.xsd")
    # Ohne diese Datei gälte jeder Inhalt des Erweiterungsbereichs (z. B. Signaturen) als Fehler.
    copy(ubl / "common/UBL-ExtensionContentDataType-2.1.xsd", "xsd/ubl/ExtensionContentDataType.xsd")
    copy(ubl / "maindoc/UBL-Invoice-2.1.xsd", "xsd/ubl/Invoice.xsd")
    copy(ubl / "maindoc/UBL-CreditNote-2.1.xsd", "xsd/ubl/CreditNote.xsd")
    # Peppol BIS Billing 3.0
    pep = clone("OpenPEPPOL/peppol-bis-invoice-3")
    for s in ("UBL", "CII"):
        copy(pep / f"rules/sch/PEPPOL-EN16931-{s}.sch", f"sch/PEPPOL-{s}.sch")
    # Factur-X / ZUGFeRD 2.x
    fx = clone("akretion/factur-x") / "src/facturx/xsd_and_schematron"
    for p in ("minimum", "basicwl", "basic", "extended"):
        d = fx / f"facturx-{p}"
        xslt = next(f for f in d.iterdir() if f.suffix in (".xsl", ".xslt"))
        xslt_to_sch(xslt, next(d.glob("*codedb.xml")), f"sch/FACTURX-{p}.sch")
        for f in d.glob("*.xsd"):
            copy(f, f"xsd/fx-{p}/{f.name}")
    # ZUGFeRD 1.0
    mu = clone("ZUGFeRD/mustangproject") / "validator/src/main/resources"
    copy(mu / "ZUGFeRD_1p0.sch", "sch/ZUGFeRD-1.0.sch")
    for f in (mu / "schema/ZF_10").glob("*.xsd"):
        copy(f, f"xsd/zf1/{f.name}")
    (OUT / "VERSIONS.txt").write_text("\n".join(versions) + "\n", encoding="utf-8")


main()
