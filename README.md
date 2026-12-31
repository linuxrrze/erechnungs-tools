# erechnung

Zeigt, prüft und repariert E-Rechnungen unter Linux und Windows: in einem eigenen Fenster, im Browser oder im Terminal.
Ohne Java, und die Rechnungen bleiben auf dem eigenen Rechner.

| Format | Ansehen | Prüfen |
|---|---|---|
| XRechnung 3.0 (UBL und CII, auch Extension und CVD) | ja | Schema, EN 16931, XRechnung |
| ZUGFeRD 2.x / Factur-X (PDF oder XML), alle Profile | ja | Schema, Regeln des Profils, PDF-Metadaten |
| Peppol BIS Billing 3.0 | ja | Schema, EN 16931, Peppol |
| andere Rechnungen nach EN 16931 | ja | Schema, EN 16931 |
| ZUGFeRD 1.0 | ja | Schema, Regeln, Rechenprobe |

![Fenster mit geöffneter Rechnung](docs/bilder/fenster.png)

**Inhalt:** [Installation](#installation) · [Schnellstart](#schnellstart) · [Fenster](#anleitung-fenster) · [Browser](#anleitung-oberfläche-im-browser) ·
[Terminal](#anleitung-terminal) · [Häufige Fragen](#häufige-fragen) · [Wie geprüft wird](#wie-geprüft-wird) ·
[Signaturen](#signaturen) · [Reparatur](#reparatur)

## Installation

Es gibt zwei Programme mit derselben Prüfung. Sie lassen sich einzeln oder zusammen installieren:

| Programm | Bedienung |
|---|---|
| `erechnung-gui` | eigenes Fenster |
| `erechnung` | Terminal, dazu mit `erechnung gui` eine Oberfläche im Browser |

### Windows

Für Windows 10 und 11 (64 Bit). Von der [Release-Seite](https://github.com/linuxrrze/erechnungs-tools/releases)
`erechnung-…-windows-x64.zip` laden, ganz entpacken und `erechnung-gui.exe` starten. Installiert wird nichts;
`erechnung.exe` für die Eingabeaufforderung liegt bei.

Das Programm ist nicht signiert, deshalb warnt Windows möglicherweise vor einem unbekannten Herausgeber. Stammt die Datei
von der Release-Seite, geht es über „Weitere Informationen“ und „Trotzdem ausführen“ weiter.

### Debian und Ubuntu (apt)

Für Debian ab 12 und Ubuntu ab 22.04 (amd64, arm64) gibt es die Pakete `erechnung` und `erechnung-gui` im APT-Repository
[deb-repos](https://github.com/linuxrrze/deb-repos). Schlüssel und Paketquelle einmal einrichten, dann installieren:

```sh
sudo install -d -m 0755 /etc/apt/keyrings
sudo curl -fsSLo /etc/apt/keyrings/deb-repos.asc https://linuxrrze.github.io/deb-repos/deb-repos.asc
sudo tee /etc/apt/sources.list.d/erechnungs-tools.sources <<EOF
Types: deb
URIs: mirror+https://linuxrrze.github.io/deb-repos/erechnungs-tools/mirrors.txt
Suites: stable
Components: main
Architectures: $(dpkg --print-architecture)
Signed-By: /etc/apt/keyrings/deb-repos.asc
EOF
sudo apt update
sudo apt install erechnung-gui erechnung
```

Neue Versionen kommen danach mit `sudo apt update && sudo apt upgrade`.

Entfernen:

```sh
sudo apt remove erechnung erechnung-gui
sudo rm /etc/apt/sources.list.d/erechnungs-tools.sources
sudo rm /etc/apt/keyrings/deb-repos.asc      # nur wenn keine andere Quelle aus deb-repos den Schlüssel braucht
```

Ohne Paketquelle: das `.deb` von der [Release-Seite](https://github.com/linuxrrze/erechnungs-tools/releases) laden und
mit `sudo apt install ./erechnung_*.deb` installieren. Neue Versionen kommen dann nicht von selbst.

### Aus dem Quellcode

Nötig ist ein aktuelles [Rust](https://rustup.rs). Im Verzeichnis dieses Projekts:

```sh
cargo install --path .
```

Danach steht der Befehl `erechnung` zur Verfügung. Ohne Installation geht es auch: `cargo build --release` legt das
Programm unter `target/release/erechnung` ab.

Das Fensterprogramm ist ein eigenes Paket im selben Verzeichnis: `cargo install --path gui`. Unter Linux braucht der Bau
`libfontconfig1-dev` und `pkg-config`, unter Windows die C++-Build-Tools von Microsoft.

## Schnellstart

Mit Fenster: `erechnung-gui` starten und Rechnungen öffnen. Im Terminal:

Zum Ausprobieren liegen zwei erfundene Rechnungen bei, eine gültige und eine mit Fehlern. Beim apt-Paket liegen sie
unter `/usr/share/doc/erechnung/`; dorthin vorher mit `cd` wechseln.

```sh
erechnung gui                                              # Oberfläche öffnen und Dateien hineinziehen
erechnung pruefen docs/beispiele/rechnung-fehlerhaft.xml   # oder direkt im Terminal prüfen
```

## Anleitung: Fenster

`erechnung-gui` über das Startmenü („E-Rechnungen“), im Terminal oder unter Windows per Doppelklick starten.

1. **Öffnen:** „Öffnen …“ oder Strg+O, auch mehrere Dateien auf einmal. Unter Windows und X11 lassen sich Dateien auch in
   das Fenster ziehen, unter Wayland nicht. `erechnung-gui rechnung.pdf` öffnet eine Datei direkt.
2. **Rechnung:** Inhalt des XML; Texte lassen sich markieren und kopieren, Anhänge speichern.
3. **Meldungen:** Fehler, Warnungen und Hinweise mit Fundstelle. Hier lässt sich auch eine eigene Signaturdatei mitprüfen.
4. **Alle Prüfungen:** jede einzelne Regel mit Ergebnis, nach Status und Text filterbar.
5. **Reparatur:** behebt formale Fehler in einer Kopie, wie unten für den Browser beschrieben. Eine geöffnete Rechnung wird
   nie überschrieben.

**Drucken:** „Als HTML speichern …“, dann „Im Browser öffnen“ und von dort drucken. Strg+W schließt die gezeigte Rechnung.

## Anleitung: Oberfläche im Browser

![Oberfläche im Browser](docs/bilder/rechnung.png)

### 1. Starten und Rechnungen öffnen

`erechnung gui` öffnet die Oberfläche im Browser. Geht kein Browser auf, die im Terminal angezeigte Adresse selbst öffnen.

![Startseite](docs/bilder/start.png)

Rechnungen als XML oder PDF in das Fenster ziehen oder „Dateien öffnen“ wählen, auch mehrere auf einmal. Links erscheint
die Liste mit Verkäufer, Betrag und Prüfergebnis, rechts die ausgewählte Rechnung.

### 2. Rechnung ansehen

Der Reiter „Rechnung“ zeigt den Inhalt des XML lesbar an, wie im Bild oben. Anhänge stehen am Ende. „Drucken“ und
„Als HTML speichern“ geben die Ansicht weiter; die HTML-Datei enthält auch das Prüfergebnis.

### 3. Prüfergebnis lesen

![Reiter Prüfung mit Meldungen](docs/bilder/pruefung.png)

| Meldung | Bedeutung |
|---|---|
| **Fehler** | Verstoß gegen eine Pflichtregel. Die Rechnung ist ungültig. |
| **Warnung** | Sollte behoben werden, macht die Rechnung aber nicht ungültig. |
| **Hinweis** | Zur Information. |

Unter jeder Meldung steht die Stelle im XML. „Alle Prüfungen“ führt auch die bestandenen auf und lässt sich nach Status
filtern und durchsuchen, etwa nach `BT-10`.

### 4. Reparieren

![Reiter Reparatur mit ergänzter Leitweg-ID](docs/bilder/reparatur.png)

Der Reiter „Reparatur“ nennt, was sich ohne Kenntnis des Sachverhalts beheben lässt. Fehlt die Leitweg-ID oder eine
elektronische Adresse, kann man sie eintragen und mit „Einsetzen und neu prüfen“ übernehmen. „Reparierte Kopie speichern“
legt eine neue Datei an; das Original bleibt unverändert. Was die Reparatur nicht tut, steht unter [Reparatur](#reparatur).

### 5. Signatur prüfen

Signaturen im PDF oder XML werden ohne Zutun mitgeprüft. Eine nachträglich veränderte Rechnung fällt sofort auf:

![Meldung über eine nach dem Signieren veränderte Rechnung](docs/bilder/signatur.png)

Liegt die Signatur in einer eigenen Datei, im Reiter „Prüfung“ auf „Signaturdatei dazu prüfen“ klicken.

### 6. Beenden

„Programm beenden“ unten links oder Strg+C im Terminal. Nur den Tab zu schließen genügt nicht.

Das Programm ist nur auf diesem Rechner erreichbar (127.0.0.1), verlangt den zufälligen Schlüssel aus der angezeigten
Adresse und speichert nichts. Nach dem Neuladen der Seite ist die Liste deshalb leer.

## Anleitung: Terminal

### Ansehen

```console
$ erechnung zeigen docs/beispiele/rechnung.xml
Rechnung RE-2026-0412

Rechnungsdatum               01.12.2026
Fällig am                    31.12.2026
…
```

### Prüfen

```console
$ erechnung pruefen docs/beispiele/rechnung-fehlerhaft.xml
Ungültig: 3 Fehler, 1 Warnung
XRechnung 3.0, UBL 2.1 Invoice
Geprüft: XML-Schema UBL 2.1 Invoice; EN 16931 (CEN, UBL): 982 Regeln; XRechnung (KoSIT): 77 Regeln

Fehler XSD XML-Schema
  „01.12.2026“ ist kein gültiges Datum (JJJJ-MM-TT)
  bei /Invoice/cbc:IssueDate
…
```

### Reparieren

```console
$ erechnung reparieren docs/beispiele/rechnung-fehlerhaft.xml --probe --setze BT-10=04011000-12345-34
Vorher:  Ungültig: 3 Fehler, 1 Warnung
Nachher: Gültig

Änderungen:
  - BT-10 nach Ihrer Vorgabe ergänzt: 04011000-12345-34
  - IssueDate: Datum „01.12.2026“ → „2026-12-01“
  - Leeres Element Description entfernt
```

Ohne `--probe` entsteht daneben `rechnung-fehlerhaft-repariert.xml`. Vorhandene Dateien werden nie überschrieben.

### Alle Befehle

```sh
erechnung gui                              # Oberfläche im Browser; --port, --kein-browser
erechnung zeigen rechnung.pdf              # lesbare Ansicht im Terminal
erechnung pruefen *.xml *.pdf              # alle Meldungen; --kurz nur das Ergebnis
erechnung pruefen --alle rechnung.xml      # jede einzelne Prüfung mit Status, auch bestandene
erechnung pruefen r.xml --signatur r.p7s   # Signatur in eigener Datei mitprüfen
erechnung reparieren rechnung.xml          # formale Fehler in einer Kopie beheben; --probe zeigt nur an
erechnung html rechnung.xml --oeffnen      # HTML-Seite mit Prüfergebnis und Anhängen
erechnung xml rechnung.pdf -o rechnung.xml # eingebettetes XML herausholen
erechnung anhaenge rechnung.xml -o ordner  # Anhänge speichern
erechnung regeln                           # Stand der eingebauten Regelwerke
```

`erechnung BEFEHL --help` erklärt alle Optionen. `zeigen` und `pruefen` liefern mit `--json` maschinenlesbare Ausgaben.

Exit-Codes von `pruefen`: 0 = alle gültig, 1 = mindestens eine ungültig, 2 = Datei nicht prüfbar.

## Häufige Fragen

**„PDF ohne eingebettete Dateien: eine gewöhnliche PDF-Rechnung ist keine E-Rechnung“**
Das PDF enthält kein XML und damit keine auswertbaren Rechnungsdaten. Prüfen lässt es sich nicht.

**Warnungen zu Dateiname oder XMP-Metadaten im PDF**
Das XML ist in Ordnung, nur die Verpackung im PDF weicht von ZUGFeRD/Factur-X ab. Bei Rechnungen innerhalb Deutschlands
macht das die Rechnung nicht ungültig.

**„Profil nicht erkannt“**
Die Rechnung nennt keinen Standard, den das Programm kennt. Geprüft wird dann nur gegen die Kernnorm EN 16931.

**Die Rechnung ist ungültig. Was tun?**
Den Aussteller um eine berichtigte Rechnung bitten und ihm die Meldungen mitschicken. Eine reparierte Kopie hilft beim
Einlesen, ersetzt aber keine Berichtigung.

## Wie geprüft wird

Das Programm führt die originalen Schematron-Regeln und XML-Schemas der Herausgeber aus (`rules/`),
mit eigenem XPath-2.0- und XSD-Interpreter. Für XRechnung gelten die abweichenden Schweregrade aus der
KoSIT-Prüfkonfiguration. Die Meldungstexte stammen aus den Regelwerken und sind deshalb teils englisch.

Grenzen:

- Es ersetzt nicht den amtlichen KoSIT-Validator, wenn ein förmlicher Prüfbericht verlangt ist.
- Bei PDFs werden Einbettung und Metadaten geprüft, nicht die vollständige PDF/A-3-Konformität und nicht,
  ob das sichtbare PDF dasselbe sagt wie das XML.
- Verstöße der PDF-Hülle gegen ZUGFeRD/Factur-X (Dateiname, Metadaten, PDF/A) sind bei Rechnungen innerhalb
  Deutschlands nur Warnungen, weil das XML die Rechnung ist (BR-FX-DE-03 der Spezifikation), sonst Fehler.
- UBL-Erweiterungen werden nicht geprüft.
- „Gültig“ heißt formal richtig, nicht sachlich richtig.
- FatturaPA, ebInterface, EDIFACT und Order-X werden nicht unterstützt.

## Signaturen

`pruefen` prüft Signaturen in PDFs (PAdES, PKCS#7), im XML (XMLDSig, XAdES) und in eigenen Dateien (`--signatur`):
ob der Inhalt seit dem Signieren unverändert ist, ob die Signatur die Rechnung ganz abdeckt und wen das Zertifikat
nennt. Unterstützt werden RSA (PKCS#1, PSS) und ECDSA (NIST, Brainpool) mit SHA-1 und SHA-2.

Eine XRechnung mit Signatur im XML ist nach den KoSIT-Regeln ungültig (leere Elemente sind verboten, eine
XML-Signatur enthält aber immer welche). Für XRechnungen eignen sich daher nur Signaturen in eigener Datei oder am PDF.

Nicht geprüft wird, ob der Aussteller vertrauenswürdig ist (EU-Vertrauensliste), ob das Zertifikat gesperrt wurde und
ob Zeitstempel echt sind. Ein selbst ausgestelltes Zertifikat kann jeden beliebigen Namen tragen.

## Reparatur

`reparieren` schreibt eine Kopie und ändert nur, was eindeutig ist: Reihenfolge der Elemente, Kodierung, Schreibweise
von Datum, Zahl, IBAN und Codes, leere Elemente, Kennzeichen für E-Mail-Adressen, den Vorgabewert für den
Geschäftsprozess sowie Dateiname und Metadaten der PDF-Hülle. Jeder Schritt wird nur übernommen, wenn die Rechnung
danach weniger Beanstandungen und keine neuen Fehler hat.

Beträge werden nicht korrigiert und fehlende Angaben nicht erfunden. Leitweg-ID (BT-10) und elektronische Adressen
(BT-34, BT-49) lassen sich vorgeben: `--setze BT-10=04011000-12345-34`. Signierte Rechnungen werden nicht verändert.
Rechtlich berichtigen kann eine Rechnung nur, wer sie ausgestellt hat; aufzubewahren ist das Original.

## Regelwerke aktualisieren

```sh
python3 tools/update-rules.py && cargo test
```

`cargo test` gleicht den Interpreter mit den Testsuiten von CEN, KoSIT und OpenPeppol ab.

## Paket selbst bauen

```sh
python3 tools/lizenzen.py && cargo deb && cargo deb -p erechnung-gui
```

`tools/lizenzen.py` stellt die Lizenzhinweise aller Rust-Bibliotheken im Programm zusammen, passend zu `Cargo.lock`. Das
Skript bricht ab, wenn ein Lizenztext fehlt oder eine noch nicht geprüfte Lizenz hinzukommt. Nach dem Ändern von
Abhängigkeiten sollte es deshalb vor dem Tag einmal laufen.

## Neue Version veröffentlichen

Version in `Cargo.toml` erhöhen, committen, `main` übertragen und erst danach ein passendes Tag, zum Beispiel:

```sh
git push origin main
git tag v0.1.5 && git push origin v0.1.5
```

GitHub Actions testet, baut die `.deb`-Pakete und die ZIP-Datei für Windows und legt das Release an. Dieselben Schritte ohne
Release laufen bei jedem Push auf `main`; das Tag erst setzen, wenn sie dort durchgelaufen sind.

Nach dem Release startet der Workflow den von `deb-repos`, das neue Paket ist dann nach wenigen Minuten im APT-Repository.
Dafür braucht er das Secret `DEB_REPOS_TOKEN`: ein Fine-grained Token für `linuxrrze/deb-repos`, nur mit der Berechtigung
*Actions: read and write*. Fehlt es oder ist es abgelaufen, gibt es nur eine Warnung; `deb-repos` sucht auch selbst alle drei
Stunden nach neuen Releases.

## Lizenz

Copyright (C) 2026 Marcel Ritter

Dieses Programm ist freie Software unter der GNU General Public License, Version 3 oder (nach Wahl) jeder späteren
Version (`GPL-3.0-or-later`), siehe [LICENSE](LICENSE). Es wird ohne jede Gewährleistung bereitgestellt.

`erechnung-gui` nutzt [Slint](https://slint.dev) unter der GPL-3.0; das fertige Fensterprogramm steht deshalb insgesamt unter
der GPL Version 3, nicht unter einer späteren.

Die Lizenz gilt für den eigenen Code. Regelwerke, Schemas und Testdaten Dritter behalten ihre eigenen Bedingungen.
Lizenztexte und Urheberhinweise stehen in [lizenzen/HINWEISE.md](lizenzen/HINWEISE.md).

## Fremde Bestandteile

| Inhalt | Herkunft | Lizenz |
|---|---|---|
| EN-16931-Regeln, Tests | ConnectingEurope/eInvoicing-EN16931 | EUPL 1.2 |
| XRechnung-Regeln, Szenarien, Tests | KoSIT (itplr-kosit) | Apache 2.0 |
| Peppol-Regeln, Tests | OpenPEPPOL/peppol-bis-invoice-3 | keine Lizenz angegeben, Weitergabe ungeklärt (siehe unten) |
| Factur-X-Regeln und -Schemas | FNFE-MPE/FeRD, über akretion/factur-x | Apache 2.0 laut [FeRD][ferd] |
| ZUGFeRD-1.0-Regeln und -Schema | FeRD, über ZUGFeRD/mustangproject | FeRD-Nutzungsrechte im Kopf der Regeldatei; Apache 2.0 laut [FeRD][ferd] |
| UBL-2.1-Schemas | OASIS | OASIS IPR Policy |
| CII-Schemas | UN/CEFACT | siehe Dateikopf |
| Rust-Bibliotheken | crates.io, siehe `Cargo.lock` | je Bibliothek, erzeugt durch `tools/lizenzen.py` |
| Signierte UBL-Beispiele | OASIS, UBL 2.1 | OASIS IPR Policy |
| Beispiel-PDFs | ZUGFeRD/corpus | siehe `tests/data/pdf/LICENSE` |

[ferd]: https://www.ferd-net.de/en/ueber-uns/ressourcen-1/veroeffentlichungen/disclaimer-and-rights-of-use-zugferd

**Peppol:** Das Repository von OpenPeppol nennt keine Lizenz. Die Dokumentation zu BIS Billing 3.0 untersagt, das
Dokument ohne Zustimmung von OpenPeppol AISBL zu ändern oder weiterzugeben; ob das auch für die Regeldateien gilt,
steht dort nicht. Wer das Programm mit diesen Regeln weitergibt, sollte das berücksichtigen.

**EN 16931:** Das Programm setzt das semantische Datenmodell der EN 16931-1 und die beiden verpflichtenden Syntaxen um.
Die Wiedergabe erfolgt mit Genehmigung von CEN und den nationalen Normungsorganisationen als Rechteinhabern. Sie
haften nicht für Inhalt und Umsetzung und geben keine Gewährleistung. Im Zweifel gilt der offizielle Normtext, den
die nationalen Normungsorganisationen bereitstellen.
