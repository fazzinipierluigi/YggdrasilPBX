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
];
const platformPages = [
  ['piattaforma-dashboard', '/platform/'],
  ['piattaforma-trunk-ip', '/platform/admin/trunks'],
  ['piattaforma-chiamate', '/platform/admin/calls'],
];

// Solo le pagine indicate, se c'è un filtro (i login restano).
const only = (process.env.YGGDRASIL_SHOTS_ONLY || '').split(',').map((n) => n.trim()).filter(Boolean);
const wanted = ([name]) => only.length === 0 || only.includes(name);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const failures = [];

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
  if (m.id && pending.has(m.id)) {
    const { ok, ko } = pending.get(m.id);
    pending.delete(m.id);
    if (m.error) ko(new Error(`${m.error.message}`)); else ok(m.result);
  }
};
const cmd = (method, params = {}) =>
  new Promise((ok, ko) => {
    const id = ++nextId;
    pending.set(id, { ok, ko });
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
        await go(path);
        if (before) {
          await evaluate(before);
          await sleep(2000);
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
