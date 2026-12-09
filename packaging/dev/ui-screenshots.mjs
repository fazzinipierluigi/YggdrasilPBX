#!/usr/bin/env node
// Screenshot automatici della UI web sulla demo (chromium headless via CDP).
// Uso: node ui-screenshots.mjs <cartella>
//   YGGDRASIL_DEMO_URL  base della demo (default http://localhost:8090; dal
//                       browser il cookie Secure vale solo su localhost)
//   CHROMIUM            eseguibile (default chromium)
//   YGGDRASIL_SHOTS_ONLY nomi delle pagine separati da virgole (default: tutte)
// Produce <cartella>/<tema>-<larghezza>-<pagina>.png per tema chiaro|scuro e
// larghezze 1440x900 e 390x844, pagina intera. Servono Node >= 22 (WebSocket
// e fetch globali) e i dati d'esempio ('run-demo.sh seed'). Esce con 1 se una
// pagina non si carica (stato HTTP >= 400, errore di rete) o un login fallisce.
import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const outDir = process.argv[2] ? resolve(process.argv[2]) : null;
if (!outDir) {
  console.error('uso: node ui-screenshots.mjs <cartella>');
  process.exit(2);
}
const base = (process.env.YGGDRASIL_DEMO_URL || 'http://localhost:8090').replace(/\/+$/, '');
const tenant = 'demo';
const password = 'password123';

// Scrive 7 giorni nella conservazione e preme il salvataggio: compare la
// conferma con il numero delle registrazioni da cancellare.
const retentionConfirm = `(async () => {
  const input = document.getElementById('field-retention-days');
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, '7');
  input.dispatchEvent(new Event('input', { bubbles: true }));
  const save = [...document.querySelectorAll('button')].find((b) => b.textContent.includes('Salva conservazione'));
  save.click();
})()`;

const themes = ['chiaro', 'scuro'];
const sizes = [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
];

// Apre la scheda `label` di una pagina a schede (Sicurezza, Backup, Telefoni).
const securityTab = (label) => `(async () => {
  const tab = [...document.querySelectorAll('[data-name="TabsTrigger"]')].find((b) => b.textContent.trim() === ${JSON.stringify(label)});
  tab.click();
  await new Promise((ok) => setTimeout(ok, 400));
})()`;
// Apre il primo dialogo il cui pulsante visibile ha il titolo (o il testo) `label`. Attende
// l'idratazione: i pulsanti delle righe aprono il dialogo da un gestore client.
const openDialogBody = (label) => `await new Promise((ok) => setTimeout(ok, 1500));
    const buttons = [...document.querySelectorAll('button')].filter((b) => b.offsetParent !== null);
    const open = buttons.find((b) => b.getAttribute('title') === ${JSON.stringify(label)})
      ?? buttons.find((b) => b.textContent.trim() === ${JSON.stringify(label)});
    open.click();
    await new Promise((ok) => setTimeout(ok, 500));`;
const openDialog = (label) => `(async () => {
    ${openDialogBody(label)}
  })()`;
// Pagine del tenant: i percorsi di `tenant_nav` (crates/yggdrasil-ui/src/layout.rs)
// più i moduli di creazione. [nome del file, percorso].
const tenantPages = [
  ['dashboard', `/${tenant}/`],
  ['interni', `/${tenant}/admin/extensions`],
  ['code', `/${tenant}/admin/queues`],
  ['trunk', `/${tenant}/admin/trunks`],
  ['rotte-uscita', `/${tenant}/admin/outbound-routes`],
  ['rotte-entrata', `/${tenant}/admin/inbound-routes`],
  ['orari', `/${tenant}/admin/schedules`],
  ['classi', `/${tenant}/admin/classes`],
  ['chiamate-attive', `/${tenant}/admin/calls`],
  ['registro', `/${tenant}/admin/cdr`],
  // Registrazioni (Fase 2, pezzo 6): elenco, dettaglio del registro con
  // ascolto ed «Esporta» (apre le righe registrate), conservazione con la
  // conferma (7 giorni: la registrazione di 20 giorni fa verrebbe cancellata).
  ['registrazioni', `/${tenant}/admin/recordings`],
  ['registro-dettaglio', `/${tenant}/admin/cdr`, `(async () => {
    for (const mark of document.querySelectorAll('[data-name="CdrRecorded"]')) {
      mark.closest('[data-slot="grid-row"]')?.click();
      await new Promise((ok) => setTimeout(ok, 300));
    }
  })()`],
  ['registrazioni-conferma', `/${tenant}/admin/recordings`, retentionConfirm],
  ['impostazioni-conferma', `/${tenant}/admin/settings`, retentionConfirm],
  ['impostazioni', `/${tenant}/admin/settings`],
  ['interni-nuovo', `/${tenant}/admin/extensions/new`],
  ['code-nuovo', `/${tenant}/admin/queues/new`],
  ['trunk-nuovo', `/${tenant}/admin/trunks/new`],
  ['rotte-uscita-nuova', `/${tenant}/admin/outbound-routes/new`],
  ['rotte-entrata-nuova', `/${tenant}/admin/inbound-routes/new`],
  ['classi-nuova', `/${tenant}/admin/classes/new`],
  ['orari-nuovo', `/${tenant}/admin/schedules/new`],
  // Pagine di modifica con i dati del seed: interno con due telefoni e
  // cellulare, interno con PIN, postazione condivisa, classe di servizio.
  ['interno-101', `/${tenant}/admin/extensions/101`],
  ['interno-102', `/${tenant}/admin/extensions/102`],
  // «Reti ammesse» compilate nel campo (senza salvare).
  ['interno-101-reti', `/${tenant}/admin/extensions/101`, `(() => {
    const area = document.getElementById('field-allowed_networks');
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(area, '192.168.1.0/24\\n10.20.0.0/16');
    area.dispatchEvent(new Event('input', { bubbles: true }));
    area.scrollIntoView({ block: 'center' });
  })()`],
  ['postazione-104', `/${tenant}/admin/extensions/104`],
  ['classe-italia', `/${tenant}/admin/classes/italia`],
  // Instradamento (Fase 2, pezzo 2), dati del seed: rotte con regole e
  // gruppo, trunk con listino e limite, orari «ufficio» e festività.
  ['rotta-entrata-centralino', `/${tenant}/admin/inbound-routes/centralino`],
  ['rotta-uscita-esterne', `/${tenant}/admin/outbound-routes/esterne`],
  ['trunk-provider_demo', `/${tenant}/admin/trunks/provider_demo`],
  ['trunk-provider_due', `/${tenant}/admin/trunks/provider_due`],
  ['orario-ufficio', `/${tenant}/admin/schedules/ufficio`],
  ['orario-festivita', `/${tenant}/admin/schedules/festivita`],
  // Applicazioni di chiamata (Fase 2, pezzo 3).
  ['coda-800', `/${tenant}/admin/queues/800`],
  ['audio', `/${tenant}/admin/sounds`],
  ['audio-nuovo', `/${tenant}/admin/sounds/new`],
  ['audio-benvenuto', `/${tenant}/admin/sounds/benvenuto`],
  ['ivr', `/${tenant}/admin/ivrs`],
  ['ivr-nuovo', `/${tenant}/admin/ivrs/new`],
  ['ivr-menu', `/${tenant}/admin/ivrs/menu`],
  ['ring-group', `/${tenant}/admin/ring-groups`],
  ['ring-group-nuovo', `/${tenant}/admin/ring-groups/new`],
  ['ring-group-commerciale', `/${tenant}/admin/ring-groups/commerciale`],
  // Servizi di chiamata (Fase 2, pezzo 4): parcheggio con gli slot dal
  // vivo, paging, filtro segretaria nella pagina dell'interno 101.
  ['parcheggio', `/${tenant}/admin/parking`],
  ['parcheggio-nuovo', `/${tenant}/admin/parking/new`],
  ['parcheggio-principale', `/${tenant}/admin/parking/principale`],
  ['paging', `/${tenant}/admin/paging`],
  ['paging-nuovo', `/${tenant}/admin/paging/new`],
  ['paging-tutti', `/${tenant}/admin/paging/tutti`],
  // Voicemail e conferenze (Fase 2, pezzo 5): caselle, messaggi di 101,
  // sale e sala «Riunione» con la vista dal vivo.
  ['caselle-vocali', `/${tenant}/admin/voicemail`],
  ['casella-101', `/${tenant}/admin/voicemail/101`],
  ['conferenze', `/${tenant}/admin/conferences`],
  ['conferenza-nuova', `/${tenant}/admin/conferences/new`],
  ['conferenza-850', `/${tenant}/admin/conferences/850`],
  // Telefoni (Fase 3, pezzo 1): due telefoni la prima volta (uno sul 101),
  // poi le tre schede, il dialogo della rotazione, il modulo e la pagina
  // del telefono. Il provisioning di piattaforma e lo sconosciuto li mette
  // 'run-demo.sh seed'.
  ['telefoni-seed', `/${tenant}/admin/phones`, `(async () => {
    const post = (fn, body) => fetch('/api/' + fn, {
      method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body,
    });
    await post('phone_create', 'tenant=${tenant}&mac=805ec0aa1601&vendor=yealink&model=T54W&extension=101&transport=udp&label=Reception');
    await post('phone_create', 'tenant=${tenant}&mac=000413aa2002&vendor=snom&model=D785&extension=&transport=tcp&label=Sala+riunioni');
  })()`],
  ['telefoni', `/${tenant}/admin/phones`],
  ['telefoni-sconosciuti', `/${tenant}/admin/phones?scheda=sconosciuti`, securityTab('Sconosciuti')],
  ['telefoni-impostazioni', `/${tenant}/admin/phones?scheda=impostazioni`, securityTab('Impostazioni')],
  ['telefoni-rotazione', `/${tenant}/admin/phones?scheda=impostazioni`, `(async () => {
    const tab = [...document.querySelectorAll('[data-name="TabsTrigger"]')].find((b) => b.textContent.trim() === 'Impostazioni');
    tab.click();
    await new Promise((ok) => setTimeout(ok, 400));
    const open = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Crea un URL nuovo…');
    open.click();
    await new Promise((ok) => setTimeout(ok, 500));
  })()`],
  ['telefono-nuovo', `/${tenant}/admin/phones/new`],
  ['telefono', `/${tenant}/admin/phones/80:5e:c0:aa:16:01`],
  // Utenti e ruoli (Fase 4, pezzo 1): elenco, creazione con la password
  // temporanea mostrata una volta (nome utente nuovo a ogni giro), ruoli con
  // l'editor aperto, cambio della propria password.
  ['utenti', `/${tenant}/admin/users`],
  ['utenti-nuovo', `/${tenant}/admin/users`, openDialog('Nuovo utente')],
  ['utenti-password', `/${tenant}/admin/users`, `(async () => {
    ${openDialogBody('Nuovo utente')}
    const box = document.querySelector('[data-name="NewUserDialog"]');
    const set = (id, value) => {
      const input = box.querySelector('[id$="' + id + '"]');
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    set('-username', 'prova' + Date.now().toString(36));
    set('-display-name', 'Utente di prova');
    [...box.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Crea utente').click();
    await new Promise((ok) => setTimeout(ok, 1200));
  })()`],
  ['utenti-reimposta', `/${tenant}/admin/users`, openDialog('Reimposta password')],
  ['utenti-ruoli', `/${tenant}/admin/users`, openDialog('Ruoli')],
  ['ruoli', `/${tenant}/admin/roles`],
  ['ruoli-nuovo', `/${tenant}/admin/roles`, openDialog('Nuovo ruolo')],
  ['ruoli-dettagli', `/${tenant}/admin/roles`, openDialog('Dettagli')],
  ['password', `/${tenant}/password`],
  // Applicazioni e token (Fase 4, pezzo 2): due applicazioni con un token la
  // prima volta, elenco, «Nuova applicazione», scheda con i token e dialogo
  // del token nuovo (i token di prova dei giri prima si revocano, così il
  // limite di 5 attivi non scatta).
  ['applicazioni-seed', `/${tenant}/admin/applications`, `(async () => {
    const post = (fn, body) => fetch('/api/' + fn, {
      method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body,
    });
    // Un duplicato è ignorato: l'applicazione si ritrova dall'elenco.
    await post('ui_applications_create', 'tenant=${tenant}&name=Gestionale+paghe&description=Esporta+lo+storico+delle+chiamate&grants=Cdr:Lettura,Contacts:Scrittura,ActiveCalls:Elenco');
    await post('ui_applications_create', 'tenant=${tenant}&name=CRM+commerciale&description=&grants=Contacts:Lettura');
    const list = await (await post('ui_applications_list', 'tenant=${tenant}')).json();
    const app = list.applications.find((a) => a.name === 'Gestionale paghe');
    if (app) {
      // Il token «server-paghe» del giro prima si revoca prima di ricrearlo:
      // senza, dopo 5 giri il limite dei token attivi scatta.
      const detail = await (await post('ui_applications_get', 'tenant=${tenant}&id=' + app.id)).json();
      for (const t of detail.tokens) {
        if (t.state === 'active' && t.label === 'server-paghe') {
          await post('ui_applications_token_revoke', 'tenant=${tenant}&id=' + app.id + '&token_id=' + t.id);
        }
      }
      await post('ui_applications_token_create', 'tenant=${tenant}&id=' + app.id + '&label=server-paghe&expires_on=');
    }
  })()`],
  ['applicazioni', `/${tenant}/admin/applications`],
  ['applicazioni-nuova', `/${tenant}/admin/applications`, openDialog('Nuova applicazione')],
  ['applicazione', `/${tenant}/admin/applications`, `(() => {
    const link = [...document.querySelectorAll('a')].find((a) => a.textContent.includes('Gestionale paghe'));
    location.href = link.href;
  })()`],
  ['applicazione-token', `/${tenant}/admin/applications`, `(async () => {
    const post = (fn, body) => fetch('/api/' + fn, {
      method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body,
    });
    const list = await (await post('ui_applications_list', 'tenant=${tenant}')).json();
    const app = list.applications.find((a) => a.name === 'Gestionale paghe');
    const detail = await (await post('ui_applications_get', 'tenant=${tenant}&id=' + app.id)).json();
    for (const t of detail.tokens) {
      if (t.state === 'active' && (t.label || '').startsWith('prova')) {
        await post('ui_applications_token_revoke', 'tenant=${tenant}&id=' + app.id + '&token_id=' + t.id);
      }
    }
    location.href = '/${tenant}/admin/applications/' + app.id;
  })()`],
];
// Dati d'esempio della sicurezza (Fase 2, pezzo 7), ripetibili: reti, un
// blocco manuale e qualche accesso fallito (eventi). Si chiamano dalla pagina
// della piattaforma già autenticata; un duplicato è ignorato.
const securitySeed = `(async () => {
  const post = (fn, body) => fetch('/api/' + fn, {
    method: 'POST',
    headers: { 'content-type': 'application/x-www-form-urlencoded' },
    body,
  });
  // La rete Docker della demo: l'accesso dell'host è fidato, così gli accessi
  // falliti dell'esempio non bloccano gli screenshot.
  await post('platform_security_network_add', 'network=172.16.0.0%2F12&zone=fidata&note=Rete+Docker+della+demo');
  await post('platform_security_network_add', 'network=192.168.1.0%2F24&zone=fidata&note=Ufficio+di+Milano');
  await post('platform_security_network_add', 'network=10.20.0.0%2F16&zone=fidata&note=VPN+dei+tecnici');
  await post('platform_security_network_add', 'network=198.51.100.0%2F24&zone=bloccata&note=Scansioni+ripetute');
  await post('platform_security_ban_add', 'ip=203.0.113.77&duration_s=86400&scope=sip');
  for (let i = 0; i < 2; i++) {
    await post('tenant_login', 'tenant=demo&username=nessuno&password=sbagliata');
  }
})()`;
const platformPages = [
  ['piattaforma-dashboard', '/platform/'],
  ['piattaforma-trunk-ip', '/platform/admin/trunks'],
  ['piattaforma-tenant', '/platform/admin/tenants'],
  ['piattaforma-tenant-utenti', '/platform/admin/tenants?tenant=demo'],
  ['piattaforma-chiamate', '/platform/admin/calls'],
  // Sicurezza: ogni scheda, il dialogo di «solo fidate» e lo sblocco.
  ['sicurezza-seed', '/platform/admin/security', securitySeed],
  ['sicurezza-reti', '/platform/admin/security'],
  ['sicurezza-reti-conferma', '/platform/admin/security', `(async () => {
    const open = [...document.querySelectorAll('button')].find((b) => b.textContent.includes('Solo fidate'));
    open.click();
    await new Promise((ok) => setTimeout(ok, 500));
  })()`],
  ['sicurezza-blocchi', '/platform/admin/security?scheda=blocchi', securityTab('Blocchi')],
  ['sicurezza-sblocco', '/platform/admin/security?scheda=blocchi', `(async () => {
    const tab = [...document.querySelectorAll('[data-name="TabsTrigger"]')].find((b) => b.textContent.trim() === 'Blocchi');
    tab.click();
    await new Promise((ok) => setTimeout(ok, 400));
    const open = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Sblocca');
    open.click();
    await new Promise((ok) => setTimeout(ok, 500));
  })()`],
  ['sicurezza-eventi', '/platform/admin/security?scheda=eventi', securityTab('Eventi')],
  ['sicurezza-controllo', '/platform/admin/security?scheda=controllo', securityTab('Controllo')],
  // Backup (Fase 2, pezzo 8): un backup manuale la prima volta, poi le due
  // schede con la tabella, il dialogo del ripristino (tenant e slug) e la
  // conferma di «Mostra chiave di recupero» (la chiave non si mostra).
  ['backup-seed', '/platform/admin/backup', `(async () => {
    await fetch('/api/platform_backup_run', {
      method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body: '',
    });
    await new Promise((ok) => setTimeout(ok, 8000));
  })()`],
  ['backup-stato', '/platform/admin/backup'],
  ['backup-pianificazione', '/platform/admin/backup?scheda=pianificazione', securityTab('Pianificazione')],
  ['backup-ripristino', '/platform/admin/backup', `(async () => {
    const open = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Ripristina un tenant' || b.title === 'Ripristina un tenant');
    open.click();
    await new Promise((ok) => setTimeout(ok, 500));
  })()`],
  // Provisioning della piattaforma e il dialogo dell'HTTP in chiaro.
  ['provisioning', '/platform/admin/provisioning'],
  ['provisioning-http', '/platform/admin/provisioning', `(async () => {
    const open = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === "Consenti l'HTTP in chiaro…");
    open.click();
    await new Promise((ok) => setTimeout(ok, 500));
  })()`],
  ['backup-chiave', '/platform/admin/backup', `(async () => {
    const open = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Mostra chiave di recupero');
    open.click();
    await new Promise((ok) => setTimeout(ok, 500));
  })()`],
];

// Solo le pagine indicate, se c'è un filtro (i login restano).
const only = (process.env.YGGDRASIL_SHOTS_ONLY || '').split(',').map((n) => n.trim()).filter(Boolean);
const wanted = ([name]) => only.length === 0 || only.includes(name);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const failures = [];
let seeded = false;
let backupSeeded = false;
let applicationsSeeded = false;
// Scheda di un'applicazione: apre «Nuovo token», scrive l'etichetta e crea il
// token (mostrato una volta nel dialogo).
const newTokenDialog = `(async () => {
  ${openDialogBody('Nuovo token')}
  const box = document.querySelector('[data-name="NewTokenDialog"]');
  const input = box.querySelector('#token-new-label');
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'prova-' + Date.now().toString(36));
  input.dispatchEvent(new Event('input', { bubbles: true }));
  [...box.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Crea token').click();
  await new Promise((ok) => setTimeout(ok, 1200));
})()`;
let phonesSeeded = false;

function freePort() {
  return new Promise((ok, ko) => {
    const server = createServer();
    server.once('error', ko);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => ok(port));
    });
  });
}

mkdirSync(outDir, { recursive: true });
const profile = mkdtempSync(join(tmpdir(), 'ygg-shots-'));
const port = await freePort();
const chrome = spawn(
  process.env.CHROMIUM || 'chromium',
  [
    '--headless=new',
    `--remote-debugging-port=${port}`,
    `--user-data-dir=${profile}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--hide-scrollbars',
    'about:blank',
  ],
  { stdio: 'ignore' },
);
chrome.on('error', (e) => {
  console.error(`impossibile avviare chromium: ${e.message}`);
  process.exit(1);
});

let ws = null;
function cleanup() {
  try { ws?.close(); } catch { /* già chiuso */ }
  chrome.kill();
  try { rmSync(profile, { recursive: true, force: true }); } catch { /* best effort */ }
}
process.on('exit', cleanup);
for (const sig of ['SIGINT', 'SIGTERM']) process.on(sig, () => process.exit(130));

for (let i = 0; i < 100 && !ws; i++) {
  try {
    const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
    const page = targets.find((t) => t.type === 'page');
    if (page) ws = new WebSocket(page.webSocketDebuggerUrl);
  } catch { /* chromium non è ancora pronto */ }
  if (!ws) await sleep(200);
}
if (!ws) {
  console.error('chromium non risponde sulla porta di debug');
  process.exit(1);
}
await new Promise((ok, ko) => { ws.onopen = ok; ws.onerror = () => ko(new Error('WebSocket CDP')); });

let nextId = 0;
const pending = new Map();
ws.onmessage = (e) => {
  const m = JSON.parse(e.data);
  // Un dialogo JavaScript (alert, confirm, beforeunload) bloccherebbe ogni
  // navigazione successiva: si segnala e si chiude.
  if (m.method === 'Page.javascriptDialogOpening') {
    console.error(`dialogo ${m.params.type} chiuso: ${m.params.message}`);
    ws.send(JSON.stringify({ id: ++nextId, method: 'Page.handleJavaScriptDialog', params: { accept: true } }));
    return;
  }
  if (m.id && pending.has(m.id)) {
    const { ok, ko } = pending.get(m.id);
    pending.delete(m.id);
    if (m.error) ko(new Error(`${m.error.message}`)); else ok(m.result);
  }
};
// Ogni comando CDP ha un tetto di 30 s: un renderer bloccato (per esempio
// una valutazione durante una navigazione) fa fallire lo script con il nome
// del comando invece di restare appeso per sempre.
const cmd = (method, params = {}) =>
  new Promise((ok, ko) => {
    const id = ++nextId;
    const timer = setTimeout(() => {
      pending.delete(id);
      ko(new Error(`${method}: nessuna risposta in 30 s`));
    }, 30000);
    pending.set(id, {
      ok: (v) => { clearTimeout(timer); ok(v); },
      ko: (e) => { clearTimeout(timer); ko(e); },
    });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression) => {
  const r = await cmd('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  return r.result?.value;
};

await cmd('Page.enable');
await cmd('Runtime.enable');

let size = sizes[0];
const setSize = (s) => {
  size = s;
  return cmd('Emulation.setDeviceMetricsOverride', {
    width: s.width, height: s.height, deviceScaleFactor: 1, mobile: s.width < 600,
  });
};

// Apre l'URL, aspetta l'idratazione e restituisce lo stato HTTP del documento.
async function go(path) {
  const nav = await cmd('Page.navigate', { url: base + path });
  if (nav.errorText) {
    failures.push(`${path}: ${nav.errorText}`);
    return 0;
  }
  await sleep(2500);
  const status = await evaluate(`performance.getEntriesByType('navigation')[0]?.responseStatus ?? 0`);
  if (status >= 400) failures.push(`${path}: HTTP ${status}`);
  return status;
}

async function setTheme(theme) {
  await evaluate(`localStorage.setItem('yggdrasil-tema', ${JSON.stringify(theme)})`);
  await cmd('Page.reload');
  await sleep(2500);
}

async function shot(name, theme) {
  const full = await evaluate(
    `Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0)`,
  );
  const height = Math.min(Math.max(full || size.height, size.height), 8000);
  const r = await cmd('Page.captureScreenshot', {
    format: 'png',
    captureBeyondViewport: true,
    clip: { x: 0, y: 0, width: size.width, height, scale: 1 },
  });
  const file = join(outDir, `${theme}-${size.width}-${name}.png`);
  writeFileSync(file, Buffer.from(r.data, 'base64'));
  console.log(file);
}

// Compila il form di login (utente, password) e lo invia; riesce se la
// pagina lascia /login.
async function login(loginPath, user) {
  await go(loginPath);
  await evaluate(`(() => {
    const set = (el, v) => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, v);
      el.dispatchEvent(new Event('input', { bubbles: true }));
    };
    const inputs = [...document.querySelectorAll('input')];
    set(inputs.find((i) => i.type === 'password'), ${JSON.stringify(password)});
    set(inputs.find((i) => i.type !== 'password' && i.type !== 'hidden'), ${JSON.stringify(user)});
    document.querySelector('form').requestSubmit();
  })()`);
  for (let i = 0; i < 20; i++) {
    await sleep(500);
    if (!(await evaluate('location.pathname')).endsWith('/login')) return true;
  }
  failures.push(`${loginPath}: accesso come ${user} non riuscito`);
  return false;
}

async function logout() {
  await cmd('Network.enable');
  await cmd('Network.clearBrowserCookies');
}

for (const theme of themes) {
  for (const s of sizes) {
    console.log(`== tema ${theme}, ${s.width}x${s.height}`);
    await setSize(s);
    await logout();
    // Il tema sta in localStorage dell'origine: va impostato dopo il primo
    // caricamento, poi ogni pagina lo legge da sé.
    for (const [name, path] of [
      ['login-tenant', `/${tenant}/login`],
      ['login-piattaforma', '/platform/login'],
    ]) {
      await go(path);
      await setTheme(theme);
      await shot(name, theme);
    }
    for (const [loginPath, user, pages] of [
      [`/${tenant}/login`, 'mrossi', tenantPages],
      ['/platform/login', 'admin', platformPages],
    ]) {
      if (!(await login(loginPath, user))) continue;
      for (const [name, path, before] of pages.filter(wanted)) {
        if (name === 'sicurezza-seed') {
          if (seeded) continue;
          seeded = true;
        }
        if (name === 'telefoni-seed') {
          if (phonesSeeded) continue;
          phonesSeeded = true;
        }
        if (name === 'applicazioni-seed') {
          if (applicationsSeeded) continue;
          applicationsSeeded = true;
        }
        if (name === 'backup-seed') {
          if (backupSeeded) continue;
          backupSeeded = true;
        }
        await go(path);
        if (before) {
          await evaluate(before);
          await sleep(2000);
        }
        if (name === 'applicazione-token') {
          // Dopo la navigazione alla scheda: dialogo, etichetta, «Crea token».
          await evaluate(newTokenDialog);
          await sleep(1500);
        }
        await shot(name, theme);
      }
    }
  }
}

if (failures.length > 0) {
  console.error(`\n${failures.length} problemi:`);
  for (const f of failures) console.error(`  ${f}`);
  process.exit(1);
}
// Senza uscita esplicita il WebSocket e chromium tengono vivo il processo.
process.exit(0);
