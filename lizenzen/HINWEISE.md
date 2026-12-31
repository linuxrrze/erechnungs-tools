# Hinweise zu fremden Bestandteilen

`erechnung` steht unter der GNU General Public License, Version 3 oder später. Das Programm enthält Regelwerke und
Schemas Dritter, die ihre eigenen Bedingungen behalten. Ihr Quelltext liegt in
<https://github.com/linuxrrze/erechnungs-tools> unter `rules/`, die Versionen nennt `rules/VERSIONS.txt`.

## Rust-Bibliotheken

Die Hinweise der eingebundenen Bibliotheken liegen dem Paket im selben Verzeichnis bei: `RUST-BIBLIOTHEKEN.txt` und
`RUST-STANDARDBIBLIOTHEK.html.gz`. Im Quelltext erzeugt sie `python3 tools/lizenzen.py` unter `target/lizenzen/`.

## Apache License 2.0 ([Text](Apache-2.0.txt))

- **XRechnung-Schematron und Prüfszenarien:** Koordinierungsstelle für IT-Standards (KoSIT),
  <https://github.com/itplr-kosit>. Unverändert übernommen. Der NOTICE-Text der Prüfszenarien lautet:

```text
KoSIT XML-Validator Configuration for XRechnung
Copyright 2020 Koordinierungsstelle für IT-Standards

This product includes software developed by
Coordination Office for IT-Standards (http://www.xoev.de/).
```

- **ZUGFeRD/Factur-X, Schemas und Schematron:** FeRD (AWV e.V.) und FNFE-MPE, übernommen aus
  <https://github.com/akretion/factur-x>. Die Schematron-Dateien `FACTURX-*.sch` sind **geändert**: Sie wurden mit
  `tools/update-rules.py` aus den veröffentlichten XSLT-Dateien zurückgewandelt.
- **ZUGFeRD 1.0, Schema und Schematron:** FeRD, unverändert übernommen aus
  <https://github.com/ZUGFeRD/mustangproject> (Copyright 2014 Jochen Staerk). Es gelten zusätzlich die unten
  abgedruckten Nutzungsrechte.

## European Union Public Licence 1.2 ([Text](EUPL-1.2.txt))

- **EN-16931-Schematron (UBL und CII):** <https://github.com/ConnectingEurope/eInvoicing-EN16931>, unverändert.

## Peppol BIS Billing 3.0

Unverändert übernommen aus <https://github.com/OpenPEPPOL/peppol-bis-invoice-3>, Rechteinhaber OpenPeppol AISBL. Das
Repository nennt keine Lizenz. Der Dateikopf lautet:

```text
This schematron uses business terms defined the CEN/EN16931-1 and is reproduced with permission
from CEN. CEN bears no liability from the use of the content and implementation of this schematron
and gives no warranties expressed or implied for any purpose.

Last update: 2026 November release 3.1.0.
```

## EN 16931

Das Programm setzt das semantische Datenmodell der EN 16931-1 und die beiden verpflichtenden Syntaxen um. Die Wiedergabe
erfolgt mit Genehmigung von CEN und den nationalen Normungsorganisationen (in Deutschland DIN) als Rechteinhabern. Sie
haften nicht für Inhalt und Umsetzung und geben keine Gewährleistung. Im Zweifel gilt der offizielle Normtext, den die
nationalen Normungsorganisationen bereitstellen.

## UBL-2.1-Schemas

Copyright (c) OASIS Open 2013. All Rights Reserved. Die Datei `CCTS.xsd` stammt von UN/CEFACT (Copyright 2006), für sie
gelten die Bedingungen im nächsten Abschnitt sinngemäß, siehe Dateikopf.

```text
OASIS takes no position regarding the validity or scope of any
intellectual property or other rights that might be claimed to pertain
to the implementation or use of the technology described in this
document or the extent to which any license under such rights
might or might not be available; neither does it represent that it has
made any effort to identify any such rights. Information on OASIS's
procedures with respect to rights in OASIS specifications can be
found at the OASIS website. Copies of claims of rights made
available for publication and any assurances of licenses to be made
available, or the result of an attempt made to obtain a general
license or permission for the use of such proprietary rights by
implementors or users of this specification, can be obtained from
the OASIS Executive Director.

OASIS invites any interested party to bring to its attention any
copyrights, patents or patent applications, or other proprietary
rights which may cover technology that may be required to
implement this specification. Please address the information to the
OASIS Executive Director.

This document and translations of it may be copied and furnished to
others, and derivative works that comment on or otherwise explain
it or assist in its implementation may be prepared, copied,
published and distributed, in whole or in part, without restriction of
any kind, provided that the above copyright notice and this
paragraph are included on all such copies and derivative works.
However, this document itself may not be modified in any way,
such as by removing the copyright notice or references to OASIS,
except as needed for the purpose of developing OASIS
specifications, in which case the procedures for copyrights defined
in the OASIS Intellectual Property Rights document must be
followed, or as required to translate it into languages other than
English.

The limited permissions granted above are perpetual and will not be
revoked by OASIS or its successors or assigns.

This document and the information contained herein is provided on
an "AS IS" basis and OASIS DISCLAIMS ALL WARRANTIES,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY
WARRANTY THAT THE USE OF THE INFORMATION HEREIN
WILL NOT INFRINGE ANY RIGHTS OR ANY IMPLIED
WARRANTIES OF MERCHANTABILITY OR FITNESS FOR A
PARTICULAR PURPOSE.
```

## CII-Schemas

```text
Copyright (C) UN/CEFACT (2016). All Rights Reserved.

This document and translations of it may be copied and furnished to others, and derivative works that comment on or otherwise explain it or assist in its implementation may be prepared, copied, published and distributed, in whole or in part, without restriction of any kind, provided that the above copyright notice and this paragraph are included on all such copies and derivative works. However, this document itself may not be modified in any way, such as by removing the copyright notice or references to UN/CEFACT, except as needed for the purpose of developing UN/CEFACT specifications, in which case the procedures for copyrights defined in the UN/CEFACT Intellectual Property Rights document must be followed, or as required to translate it into languages other than English.

The limited permissions granted above are perpetual and will not be revoked by UN/CEFACT or its successors or assigns.

This document and the information contained herein is provided on an "AS IS" basis and UN/CEFACT DISCLAIMS ALL WARRANTIES, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTY THAT THE USE OF THE INFORMATION HEREIN WILL NOT INFRINGE ANY RIGHTS OR ANY IMPLIED WARRANTIES OF MERCHANTABILITY OR FITNESS FOR A PARTICULAR PURPOSE.
```

## ZUGFeRD 1.0

```text
Nutzungsrechte
ZUGFeRD Datenformat Version 1.0, 25.6.2014

Zweck des Forums für elektronische Rechnungen bei der AWV e.V („FeRD“) ist u.a. die Schaffung und Spezifizierung
eines offenen Datenformats für strukturierten elektronischen Datenaustausch auf der Grundlage offener und nicht
diskriminierender, standardisierter Technologien („ZUGFeRD Datenformat“)

Das ZUGFeRD Datenformat wird nach Maßgabe des FeRD sowohl Unternehmen als auch der öffentlichen Verwaltung
frei zugänglich gemacht. Hierfür bietet FeRD allen Unternehmen und Organisationen der öffentlichen Verwaltung eine
Lizenz für die Nutzung des urheberrechtlich geschützten ZUGFeRD-Datenformats zu fairen, sachgerechten und nicht
diskriminierenden Bedingungen an.

Die Spezifikation des FeRD zur Implementierung des ZUGFeRD Datenformats ist in ihrer jeweils geltenden Fassung
abrufbar unter www.ferd-net.de.

Im Einzelnen schließt die Nutzungsgewährung ein:
=====================================

FeRD räumt eine Lizenz für die Nutzung des urheberrechtlich geschützten ZUGFeRD Datenformats in der jeweils
geltenden und akzeptierten Fassung (www.ferd-net.de) ein.
Die Lizenz beinhaltet ein unwiderrufliches Nutzungsrecht einschließlich des Rechts der Weiterentwicklung,
Weiterbearbeitung und Verbindung mit anderen Produkten.
Die Lizenz gilt insbesondere für die Entwicklung, die Gestaltung, die Herstellung, den Verkauf, die Nutzung oder
anderweitige Verwendung des ZUGFeRD Datenformats für Hardware- und/oder Softwareprodukte sowie sonstige
Anwendungen und Dienste.
Diese Lizenz schließt nicht die wesentlichen Patente der Mitglieder von FeRD ein. Als wesentliche Patente sind Patente
und Patentanmeldungen weltweit zu verstehen, die einen oder mehrere Patentansprüche beinhalten, bei denen es sich um
notwendige Ansprüche handelt. Notwendige Ansprüche sind lediglich jene Ansprüche der Wesentlichen Patente, die durch
die Implementierung des ZUGFeRD Datenformats notwendigerweise verletzt würden.
Der Lizenznehmer ist berechtigt, seinen jeweiligen Konzerngesellschaften ein unbefristetes, weltweites, nicht übertragbares,
unwiderrufliches Nutzungsrecht einschließlich des Rechts der Weiterentwicklung, Weiterbearbeitung und Verbindung mit
anderen Produkten einzuräumen.

Die Lizenz wird kostenfrei zur Verfügung gestellt.

Außer im Falle vorsätzlichen Verschuldens oder grober Fahrlässigkeit haftet FeRD weder für Nutzungsausfall, entgangenen
Gewinn, Datenverlust, Kommunikationsverlust, Einnahmeausfall, Vertragseinbußen, Geschäftsausfall oder für Kosten,
Schäden, Verluste oder Haftpflichten im Zusammenhang mit einer Unterbrechung der Geschäftstätigkeit, noch für konkrete,
beiläufig entstandene, mittelbare Schäden, Straf- oder Folgeschäden und zwar auch dann nicht, wenn die Möglichkeit der
Kosten, Verluste bzw. Schäden hätte normalerweise vorhergesehen werden können.
```
