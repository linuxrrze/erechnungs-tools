'use strict';
// Alle Inhalte aus Rechnungen kommen als Text in die Seite, nie als HTML. Die Rechnungsansicht läuft in einem
// abgeschotteten Rahmen ohne Skripte.

const $ = id => document.getElementById(id);
const SEVERITY = { error: 'Fehler', warning: 'Warnung', info: 'Hinweis' };
const STATUS = { ...SEVERITY, unchecked: 'nicht geprüft', passed: 'bestanden', not_applicable: 'nicht zutreffend' };
const TABS = { invoice: 'Rechnung', checks: 'Prüfung', repair: 'Reparatur' };
const FIELDS = {
  'BT-10': ['Leitweg-ID oder Käuferreferenz', '04011000-12345-34'],
  'BT-34': ['Elektronische Adresse des Verkäufers', 'rechnung@example.com'],
  'BT-49': ['Elektronische Adresse des Käufers', 'eingang@example.com oder 0204:991-12345-67'],
};

const docs = [];
let current = null;
let tab = 'invoice';
let shown = 'performed';
let search = '';
let running = 0;
let nextId = 1;

function el(tag, props = {}, ...kids) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === 'class') n.className = v;
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (v === true) n.setAttribute(k, '');
    else if (v !== false && v != null) n.setAttribute(k, v);
  }
  n.append(...kids.flat().filter(k => k != null && k !== false));
  return n;
}

function base64(file) {
  return new Promise((done, fail) => {
    const r = new FileReader();
    r.onload = () => done(r.result.slice(r.result.indexOf(',') + 1));
    r.onerror = () => fail(new Error('Datei nicht lesbar. Wurde sie seit dem Öffnen geändert oder verschoben? Bitte erneut öffnen.'));
    r.readAsDataURL(file);
  });
}

async function call(action, d, extra = {}) {
  const body = { data: await base64(d.file), ...extra };
  if (d.signature) body.signature = await base64(d.signature);
  let r;
  try {
    r = await fetch(action, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  } catch {
    throw new Error('Keine Verbindung zum Programm. Läuft „erechnung gui“ noch?');
  }
  const j = await r.json().catch(() => ({ error: `Unerwartete Antwort (${r.status})` }));
  if (j.error) throw new Error(j.error);
  return j;
}

function save(name, bytes, type) {
  const url = URL.createObjectURL(new Blob([bytes], { type }));
  const a = el('a', { href: url, download: name });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10000);
}

// ---------------------------------------------------------------- Dateien

function add(files) {
  for (const file of files) {
    const signature = /\.(p7s|sig)$/i.test(file.name);
    if (signature && current) {
      attach(current, file);
      continue;
    }
    const d = { id: nextId++, file, state: 'waiting', values: {} };
    docs.push(d);
    // Beim Öffnen vieler Dateien bleibt die erste sichtbar.
    if (!current || file === files[0]) current = d;
  }
  render();
  work();
}

function attach(d, file) {
  d.signature = file;
  d.repair = null;
  d.state = 'waiting';
  tab = 'checks';
  render();
  work();
}

// Wenige Prüfungen gleichzeitig, damit der Rechner bedienbar bleibt
function work() {
  while (running < 3) {
    const d = docs.find(d => d.state === 'waiting');
    if (!d) return;
    running++;
    d.state = 'running';
    renderList();
    call('pruefen', d)
      .then(r => { d.result = r; d.error = null; d.state = 'done'; })
      .catch(e => { d.result = null; d.error = e.message; d.state = 'done'; })
      .finally(() => {
        running--;
        $('live').textContent = `${d.file.name}: ${d.error || d.result.verdict}`;
        if (docs.includes(d)) d === current ? render() : renderList();
        work();
      });
  }
}

function close(d) {
  const i = docs.indexOf(d);
  docs.splice(i, 1);
  if (current === d) current = docs[Math.min(i, docs.length - 1)] || null;
  render();
}

// ---------------------------------------------------------------- Anzeige

function render() {
  renderList();
  renderMain();
}

function outcome(d) {
  if (d.state !== 'done') return ['dim', 'Wird geprüft …'];
  if (d.error) return ['error', 'Nicht prüfbar'];
  return [d.result.valid ? 'passed' : 'error', d.result.verdict];
}

function renderList() {
  const focus = document.activeElement?.dataset?.id;
  $('list').replaceChildren(...docs.map(d => {
    const [cls, text] = outcome(d);
    const r = d.result;
    return el('li', { class: d === current ? 'current' : '' },
      el('button', { class: 'item', 'data-id': d.id, 'aria-current': d === current ? 'true' : null, onclick: () => { current = d; render(); } },
        el('strong', {}, d.file.name),
        r && el('span', { class: 'dim' }, [r.seller, r.total].filter(Boolean).join(', ')),
        el('span', { class: cls }, text)),
      el('button', { class: 'close', 'aria-label': `${d.file.name} schließen`, onclick: () => close(d) }, '✕'));
  }));
  if (focus) document.querySelector(`[data-id="${focus}"]`)?.focus();
}

function renderMain() {
  const d = current;
  if (!d) {
    $('main').replaceChildren(el('div', { class: 'empty' },
      el('h2', {}, 'Rechnungen ansehen und prüfen'),
      el('p', {}, 'Ziehen Sie E-Rechnungen als XML oder PDF in dieses Fenster. Mehrere auf einmal sind möglich.'),
      el('p', { class: 'dim' }, 'XRechnung, ZUGFeRD, Factur-X, Peppol BIS. Die Dateien bleiben auf diesem Rechner.'),
      el('button', { class: 'primary', onclick: () => $('files').click() }, 'Dateien öffnen')));
    return;
  }
  const [cls, text] = outcome(d);
  const r = d.result;
  const head = el('div', { class: 'head' },
    el('div', { class: 'top' },
      el('div', {},
        el('h2', {}, r ? r.title : d.file.name),
        el('p', {}, el('span', { class: `verdict ${cls}` }, text), r && el('span', { class: 'dim' }, ` · ${r.profile}, ${r.syntax}`))),
      r && el('div', { class: 'actions' },
        el('button', { onclick: print }, 'Drucken'),
        el('button', { onclick: e => saveHtml(d, e.currentTarget) }, 'Als HTML speichern'))),
    r && el('div', { role: 'tablist', onkeydown: arrows }, Object.entries(TABS).map(([k, name]) =>
      el('button', { role: 'tab', id: `tab-${k}`, 'aria-selected': String(k === tab), 'aria-controls': 'panel', tabindex: k === tab ? 0 : -1, onclick: () => choose(k) }, name))));
  const panel = el('div', r ? { role: 'tabpanel', id: 'panel', 'aria-labelledby': `tab-${tab}` } : { id: 'panel' });
  $('main').replaceChildren(head, panel);
  if (d.error) {
    panel.append(el('div', { class: 'sheet' }, el('p', { class: 'error' }, d.error), signatureNote(d)));
  } else if (r) {
    ({ invoice: showInvoice, checks: showChecks, repair: showRepair })[tab](d, panel);
  }
}

function choose(k) {
  tab = k;
  renderMain();
  $(`tab-${k}`)?.focus();
}

function arrows(e) {
  const keys = Object.keys(TABS);
  const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
  if (step) choose(keys[(keys.indexOf(tab) + step + keys.length) % keys.length]);
}

function showInvoice(d, panel) {
  // Ohne allow-scripts: In der Rechnung kann nichts ausgeführt werden.
  const f = el('iframe', { id: 'view', title: d.result.title, sandbox: 'allow-same-origin allow-downloads allow-modals allow-popups allow-popups-to-escape-sandbox' });
  f.srcdoc = d.result.html;
  panel.append(f);
}

function print() {
  if (tab !== 'invoice') {
    choose('invoice');
    $('view').addEventListener('load', () => $('view').contentWindow.print(), { once: true });
  } else {
    $('view').contentWindow.print();
  }
}

async function saveHtml(d, button) {
  button.disabled = true;
  try {
    const r = await call('html', d);
    save(d.file.name.replace(/\.[^.]*$/, '') + '.html', r.html, 'text/html');
  } catch (e) {
    alert(e.message);
  }
  button.disabled = false;
}

function findings(list) {
  return el('ul', { class: 'findings' }, list.map(f => el('li', {},
    el('strong', { class: f.severity }, SEVERITY[f.severity]), ' ', el('strong', {}, f.id), ' ', el('span', { class: 'dim' }, f.source),
    el('p', {}, f.text),
    f.locations.slice(0, 5).map(l => el('code', {}, l)),
    f.count > 5 && el('span', { class: 'dim' }, `und ${f.count - 5} weitere Stellen`))));
}

function signatureNote(d) {
  return d.signature && el('p', { class: 'dim' }, `Signaturdatei: ${d.signature.name} `,
    el('button', { class: 'quiet', onclick: () => { d.signature = null; d.repair = null; d.state = 'waiting'; render(); work(); } }, 'entfernen'));
}

function showChecks(d, panel) {
  const r = d.result;
  const pick = el('input', { type: 'file', id: 'signature', hidden: true, accept: '.p7s,.sig,.xml', onchange: e => e.target.files[0] && attach(d, e.target.files[0]) });
  const groups = el('div');
  const fill = () => {
    const word = search.trim().toLowerCase();
    const match = c => (shown === 'all' || (shown === 'performed' ? c.status !== 'not_applicable' : shown === 'problems' ? c.status in SEVERITY : c.status === shown))
      && (!word || `${c.id} ${c.text}`.toLowerCase().includes(word));
    const sources = [...new Set(r.checks.map(c => c.source))];
    const order = Object.keys(STATUS);
    const parts = sources.map(s => {
      const all = r.checks.filter(c => c.source === s);
      const rows = all.filter(match).sort((a, b) => order.indexOf(a.status) - order.indexOf(b.status));
      if (!rows.length) return null;
      const sums = order.map(k => [all.filter(c => c.status === k).length, STATUS[k]]).filter(x => x[0]).map(x => x.join(' ')).join(', ');
      return el('details', { open: rows.length <= 12 || !!word },
        el('summary', {}, s, ' ', el('span', { class: 'dim' }, `(${sums})`)),
        el('table', {}, el('tbody', {}, rows.map(c =>
          el('tr', {}, el('td', { class: c.status }, STATUS[c.status]), el('td', {}, c.id), el('td', {}, c.text))))));
    }).filter(Boolean);
    groups.replaceChildren(...(parts.length ? parts : [el('p', { class: 'dim' }, 'Keine Prüfung passt zu dieser Auswahl.')]));
  };
  const options = { performed: 'Durchgeführte Prüfungen', problems: 'Nur Beanstandungen', passed: 'Nur bestandene', not_applicable: 'Nicht zutreffende', all: 'Alle' };
  panel.append(el('div', { class: 'sheet' },
    el('h3', {}, 'Meldungen'),
    r.findings.length ? findings(r.findings) : el('p', {}, 'Keine Beanstandungen.'),
    signatureNote(d) || el('p', {}, el('button', { onclick: () => pick.click() }, 'Signaturdatei dazu prüfen (.p7s, .xml)'), pick),
    el('h3', {}, 'Alle Prüfungen'),
    el('div', { class: 'tools' },
      el('select', { id: 'shown', 'aria-label': 'Auswahl', onchange: e => { shown = e.target.value; fill(); } },
        Object.entries(options).map(([k, t]) => el('option', { value: k, selected: k === shown }, t))),
      el('input', { id: 'search', type: 'search', placeholder: 'Regel oder Text suchen', 'aria-label': 'Prüfungen durchsuchen', value: search, oninput: e => { search = e.target.value; fill(); } })),
    groups));
  fill();
}

function showRepair(d, panel) {
  const sheet = el('div', { class: 'sheet' });
  panel.append(sheet);
  if (!d.repair) {
    sheet.append(el('p', { class: 'dim' }, 'Es wird gesucht, was sich beheben lässt …'));
    if (!d.repairing) repair(d);
    return;
  }
  const r = d.repair;
  const missing = d.result.missing;
  sheet.append(el('h3', {}, 'Automatisch behebbar'));
  if (r.error) sheet.append(el('p', { class: 'error' }, r.error));
  else if (!r.changes.length) sheet.append(el('p', {}, 'Nichts gefunden, was sich ohne Kenntnis des Sachverhalts beheben lässt.'));
  else {
    const name = d.file.name.replace(/(\.[^.]*)?$/, '-repariert$1');
    const bytes = () => Uint8Array.from(atob(r.data), c => c.charCodeAt(0));
    sheet.append(
      el('ul', {}, r.changes.map(c => el('li', {}, c))),
      el('p', {}, 'Vorher: ', el('strong', {}, d.result.verdict), el('br'), 'Nachher: ', el('strong', { class: r.valid ? 'passed' : 'error' }, r.verdict)),
      el('div', { class: 'actions' },
        el('button', { class: 'primary', onclick: () => save(name, bytes(), d.file.type || 'application/octet-stream') }, 'Reparierte Kopie speichern'),
        el('button', { onclick: () => { tab = 'invoice'; add([new File([bytes()], name, { type: d.file.type })]); } }, 'Kopie ansehen')),
      el('p', { class: 'dim' }, 'Das Original bleibt unverändert und maßgeblich. Rechtlich berichtigen kann eine Rechnung nur, wer sie ausgestellt hat.'));
  }
  if (missing.length && !r.signed) {
    sheet.append(el('h3', {}, 'Fehlende Angaben ergänzen'),
      el('form', { onsubmit: e => {
        e.preventDefault();
        for (const f of missing) d.values[f] = e.target.elements[f].value.trim();
        repair(d);
      } },
      missing.flatMap(f => [
        el('label', { for: f }, `${FIELDS[f][0]} (${f})`),
        el('input', { id: f, name: f, placeholder: FIELDS[f][1], value: d.values[f] || '', autocomplete: 'off' })]),
      el('button', { disabled: !!d.repairing }, 'Einsetzen und neu prüfen')));
  }
  if (r.findings?.length) sheet.append(el('h3', {}, r.changes.length ? 'Danach verbleibende Meldungen' : 'Meldungen'), findings(r.findings));
}

function repair(d) {
  d.repairing = true;
  const set = Object.entries(d.values).filter(x => x[1]);
  call('reparieren', d, { set })
    .then(r => { d.repair = r; })
    .catch(e => { d.repair = { error: e.message, changes: [], signed: d.result?.signed }; })
    .finally(() => {
      d.repairing = false;
      if (d === current && tab === 'repair') renderMain();
    });
}

// ---------------------------------------------------------------- Bedienung

$('open').addEventListener('click', () => $('files').click());
$('files').addEventListener('change', e => { add([...e.target.files]); e.target.value = ''; });
$('quit').addEventListener('click', async () => {
  await fetch('ende', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' }).catch(() => {});
  document.body.replaceChildren(el('div', { class: 'empty' }, el('h2', {}, 'Programm beendet'), el('p', {}, 'Dieses Fenster können Sie schließen.')));
});

let depth = 0;
const hasFiles = e => e.dataTransfer?.types.includes('Files');
addEventListener('dragenter', e => { if (hasFiles(e)) { depth++; $('drop').hidden = false; } });
addEventListener('dragleave', e => { if (hasFiles(e) && --depth <= 0) { depth = 0; $('drop').hidden = true; } });
addEventListener('dragover', e => { if (hasFiles(e)) e.preventDefault(); });
addEventListener('drop', e => {
  if (!hasFiles(e)) return;
  e.preventDefault();
  depth = 0;
  $('drop').hidden = true;
  add([...e.dataTransfer.files]);
});

render();
