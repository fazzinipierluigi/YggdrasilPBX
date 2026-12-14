#!/usr/bin/env node
// Verifica del contratto di crates/yggdrasil-ui/assets/webphone/webphone.js
// (Fase 4, pezzo 12b, Ruling 7 del piano): solo sviluppo, fuori da test.sh.
// Uso: node packaging/dev/webphone-check.mjs
// Carica lo strato in un contesto `vm` con JsSIP, getUserMedia,
// AudioContext, Web Locks, BroadcastChannel e orologio finti, e prova i
// dieci casi del piano più quelli della revisione finale. Stampa «ok <caso>»
// o «FAIL <caso>: <motivo>» per ogni caso, poi «OK n/n» (uscita 0) o
// «FAIL k/n» (uscita 1).
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';
import assert from 'node:assert/strict';

const here = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(
  join(here, '../../crates/yggdrasil-ui/assets/webphone/webphone.js'),
  'utf8',
);

const FORBIDDEN = ['sendInfo', 'refer', 'hold', 'unhold', 'renegotiate', 'sendMessage', 'subscribe'];
const CONFIG = {
  wsUrl: 'wss://pbx.example.it:8443/acme/cti/sip',
  uri: 'sip:acme-100.web@pbx.example.it',
  contactUri: 'sip:acme-100.web@k3j9x0ab.invalid;transport=ws',
  user: 'acme-100.web',
  displayName: 'Mario Rossi',
  registerExpires: 120,
};

/** Fa girare le promesse in coda (microtask e richiamate già pronte). */
async function flush() {
  for (let i = 0; i < 20; i += 1) {
    await new Promise((resolve) => setImmediate(resolve));
  }
}

/** Orologio finto: i timer partono solo con `advance`. */
function makeClock() {
  let now = 0;
  let next = 1;
  const timers = new Map();
  return {
    timers,
    setTimeout(fn, ms) {
      const id = next++;
      timers.set(id, { at: now + (ms || 0), fn, every: null });
      return id;
    },
    setInterval(fn, ms) {
      const id = next++;
      timers.set(id, { at: now + ms, fn, every: ms });
      return id;
    },
    clear(id) {
      timers.delete(id);
    },
    intervals() {
      return [...timers.values()].filter((timer) => timer.every !== null).length;
    },
    advance(ms) {
      const end = now + ms;
      for (;;) {
        const due = [...timers.entries()]
          .filter(([, timer]) => timer.at <= end)
          .sort((a, b) => a[1].at - b[1].at)[0];
        if (!due) break;
        const [id, timer] = due;
        now = timer.at;
        if (timer.every === null) timers.delete(id);
        else timer.at += timer.every;
        timer.fn();
      }
      now = end;
    },
  };
}

/** Un contesto nuovo con lo strato caricato e i finti che registrano tutto. */
function load(options = {}) {
  const log = {
    configs: [],
    uas: [],
    forbidden: [],
    touched: [],
    console: [],
    order: [],
    oscillators: [],
    lockRequests: 0,
  };
  const clock = makeClock();

  class FakePc {
    constructor() {
      this.listeners = {};
      this.iceConnectionState = 'new';
    }
    addEventListener(name, fn) {
      (this.listeners[name] ||= []).push(fn);
    }
    fire(name, event) {
      (this.listeners[name] || []).forEach((fn) => fn(event || {}));
    }
  }

  class FakeSession {
    constructor(opts) {
      this.handlers = {};
      this.calls = [];
      this.connection = new FakePc();
      const handlers = (opts && opts.eventHandlers) || {};
      Object.keys(handlers).forEach((name) => this.on(name, handlers[name]));
    }
    on(name, fn) {
      (this.handlers[name] ||= []).push(fn);
    }
    fire(name, event) {
      (this.handlers[name] || []).forEach((fn) => fn(event || {}));
    }
    terminate(opts) {
      this.calls.push(['terminate', opts || {}]);
      this.terminated = opts || {};
    }
    answer(opts) {
      this.calls.push(['answer', opts]);
    }
    sendDTMF(tone, opts) {
      this.calls.push(['sendDTMF', tone, opts]);
    }
  }
  for (const name of FORBIDDEN) {
    FakeSession.prototype[name] = function () {
      log.forbidden.push(name);
    };
  }

  class FakeUA {
    constructor(config) {
      log.order.push('ua');
      log.configs.push(config);
      log.uas.push(this);
      this.handlers = {};
      this.registers = 0;
      this.stopped = false;
      this.calls = [];
    }
    on(name, fn) {
      (this.handlers[name] ||= []).push(fn);
    }
    fire(name, event) {
      (this.handlers[name] || []).forEach((fn) => fn(event || {}));
    }
    start() {
      this.started = true;
    }
    stop() {
      this.stopped = true;
    }
    register() {
      this.registers += 1;
    }
    call(target, opts) {
      const session = new FakeSession(opts);
      session.target = target;
      session.options = opts;
      this.calls.push(session);
      this.fire('newRTCSession', { originator: 'local', session });
      return session;
    }
    incoming(number, name) {
      const session = new FakeSession();
      this.fire('newRTCSession', {
        originator: 'remote',
        session,
        request: { from: { uri: { user: number }, display_name: name } },
      });
      return session;
    }
  }
  for (const name of ['sendMessage', 'subscribe']) {
    FakeUA.prototype[name] = function () {
      log.forbidden.push(name);
    };
  }

  const JsSIP = {
    debug: {
      disable() {
        log.order.push('debug.disable');
      },
      enable() {
        log.order.push('debug.enable');
      },
    },
    WebSocketInterface: class {
      constructor(url) {
        this.url = url;
      }
    },
    UA: FakeUA,
  };

  const track = () => ({ enabled: true, stopped: false, stop() { this.stopped = true; } });
  const stream = () => {
    const tracks = [track()];
    return { getTracks: () => tracks, getAudioTracks: () => tracks };
  };

  class FakeAudioContext {
    constructor() {
      this.state = options.audioState || 'running';
      this.currentTime = 0;
      this.destination = {};
      this.listeners = [];
    }
    addEventListener(name, fn) {
      if (name === 'statechange') this.listeners.push(fn);
    }
    resume() {
      this.state = 'running';
      this.listeners.forEach((fn) => fn());
    }
    createGain() {
      return { gain: { value: 0 }, connect() {} };
    }
    createOscillator() {
      const node = {
        frequency: { value: 0 },
        connect() {},
        start() { this.started = true; },
        stop(at) {
          if (at === undefined) this.halted = true;
        },
      };
      log.oscillators.push(node);
      return node;
    }
  }

  // Web Locks: un detentore per nome, `steal` toglie il lock al detentore.
  const holders = new Map();
  const queues = new Map();
  function grantNext(name) {
    const queue = queues.get(name) || [];
    if (holders.has(name) || queue.length === 0) return;
    const request = queue.shift();
    holders.set(name, request);
    Promise.resolve(request.callback()).then(
      () => {
        if (holders.get(name) === request) holders.delete(name);
        request.resolve();
        grantNext(name);
      },
      (error) => {
        request.reject(error);
      },
    );
  }
  const locks = {
    request(name, opts, callback) {
      log.lockRequests += 1;
      return new Promise((resolve, reject) => {
        const request = { callback, resolve, reject };
        if (opts && opts.steal) {
          const current = holders.get(name);
          if (current) {
            holders.delete(name);
            current.reject(Object.assign(new Error('rubato'), { name: 'AbortError' }));
          }
          holders.set(name, request);
          Promise.resolve(callback()).then(() => {
            if (holders.get(name) === request) holders.delete(name);
            resolve();
            grantNext(name);
          });
          return;
        }
        if (!queues.has(name)) queues.set(name, []);
        queues.get(name).push(request);
        grantNext(name);
      });
    },
  };

  const channels = new Map();
  class FakeBroadcastChannel {
    constructor(name) {
      this.name = name;
      this.onmessage = null;
      if (!channels.has(name)) channels.set(name, new Set());
      channels.get(name).add(this);
    }
    postMessage(data) {
      const copy = structuredClone(data);
      for (const other of channels.get(this.name)) {
        if (other !== this) {
          setImmediate(() => other.onmessage && other.onmessage({ data: copy }));
        }
      }
    }
    close() {
      channels.get(this.name).delete(this);
    }
  }

  const fakeConsole = {};
  for (const method of ['log', 'info', 'warn', 'error', 'debug', 'trace', 'dir']) {
    fakeConsole[method] = (...args) => log.console.push([method, args.map(String).join(' ')]);
  }

  const sandbox = {
    console: fakeConsole,
    JsSIP,
    Audio: class {
      play() {
        return Promise.resolve();
      }
    },
    AudioContext: FakeAudioContext,
    BroadcastChannel: FakeBroadcastChannel,
    navigator: {
      locks,
      mediaDevices: {
        getUserMedia: (constraints) => {
          log.order.push('getUserMedia');
          log.constraints = constraints;
          if (options.mic === 'denied') {
            return Promise.reject(Object.assign(new Error('no'), { name: 'NotAllowedError' }));
          }
          return Promise.resolve(stream());
        },
        enumerateDevices: () =>
          Promise.resolve([
            { kind: 'audioinput', deviceId: 'm1', label: 'Cuffie' },
            { kind: 'videoinput', deviceId: 'v1', label: 'Camera' },
          ]),
      },
    },
    setTimeout: clock.setTimeout,
    setInterval: clock.setInterval,
    clearTimeout: clock.clear,
    clearInterval: clock.clear,
    addEventListener(name) {
      log.touched.push(`addEventListener:${name}`);
    },
  };
  // Ogni accesso a questi nomi è registrato: lo strato non deve toccarli.
  for (const name of [
    'localStorage',
    'sessionStorage',
    'indexedDB',
    'fetch',
    'XMLHttpRequest',
    'location',
    'postMessage',
    'opener',
    'parent',
  ]) {
    Object.defineProperty(sandbox, name, {
      get() {
        log.touched.push(name);
        return undefined;
      },
    });
  }
  sandbox.document = {};
  Object.defineProperty(sandbox.document, 'cookie', {
    get() {
      log.touched.push('document.cookie');
      return '';
    },
    set() {
      log.touched.push('document.cookie=');
    },
  });
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(source, sandbox, { filename: 'webphone.js' });
  const api = sandbox.YggWebPhone;
  assert.ok(api, 'window.YggWebPhone assente');
  return { api, log, clock, sandbox, FakeAudioContext };
}

/** Avvia il telefono fino al `ua.start()`; gli eventi in `events`. */
async function started(options = {}) {
  const loaded = load(options);
  const events = [];
  const config = { ...CONFIG };
  if (options.withAudio !== false) config.audioContext = new loaded.FakeAudioContext();
  const handle = loaded.api.start(config, (event) => events.push(JSON.parse(JSON.stringify(event))));
  await flush();
  const ua = loaded.log.uas[0];
  return { ...loaded, handle, events, ua, config };
}

function types(events, type) {
  return events.filter((event) => event.type === type);
}

const cases = {
  async config_no_forbidden_methods() {
    const { handle, ua, log, events } = await started();
    assert.ok(ua && ua.started, 'UA non avviato');
    const config = log.configs[0];
    assert.equal(config.sockets.length, 1);
    assert.equal(config.sockets[0].url, CONFIG.wsUrl);
    assert.equal(config.uri, CONFIG.uri);
    assert.equal(config.contact_uri, CONFIG.contactUri);
    assert.equal(config.authorization_user, CONFIG.user);
    assert.equal(config.password, '-');
    assert.equal(config.display_name, CONFIG.displayName);
    assert.equal(config.register_expires, 120);
    assert.equal(config.session_timers, false);
    assert.equal(config.use_preloaded_route, false);
    assert.equal(config.connection_recovery_min_interval, 2);
    assert.equal(config.connection_recovery_max_interval, 30);
    assert.equal(log.constraints.video, false);
    const pc = { iceServers: [], bundlePolicy: 'max-bundle', rtcpMuxPolicy: 'require' };

    // In entrata: risposta con lo stream e il pcConfig dei Valori, DTMF RFC 2833.
    const session = ua.incoming('3331234567', 'Anna');
    await flush();
    handle.answer();
    await flush();
    const answer = session.calls.find((call) => call[0] === 'answer');
    assert.ok(answer, 'answer() non chiamato');
    assert.deepEqual(JSON.parse(JSON.stringify(answer[1].pcConfig)), pc);
    assert.ok(answer[1].mediaStream, 'answer() senza mediaStream');
    session.fire('accepted');
    handle.dtmf('5');
    handle.dtmf('#');
    handle.dtmf('x');
    handle.dtmf('55');
    handle.mute(true);
    handle.mute(false);
    const dtmf = session.calls.filter((call) => call[0] === 'sendDTMF');
    assert.deepEqual(
      dtmf.map((call) => [call[1], call[2].transportType]),
      [['5', 'RFC2833'], ['#', 'RFC2833']],
    );
    handle.hangup();
    session.fire('ended', { cause: 'Terminated' });
    await flush();

    // In uscita: stesso pcConfig, destinazione sull'host del dispositivo.
    assert.equal(handle.call('0612345'), true);
    await flush();
    const out = ua.calls[0];
    assert.equal(out.target, 'sip:0612345@pbx.example.it');
    assert.deepEqual(JSON.parse(JSON.stringify(out.options.pcConfig)), pc);
    assert.ok(out.options.mediaStream);
    assert.equal(handle.call('0612'), false, 'seconda chiamata durante la prima');
    assert.equal(handle.call('12ab'), false);
    out.fire('failed', { cause: 'Busy' });
    await flush();
    handle.stop();
    assert.deepEqual(log.forbidden, [], `metodi vietati: ${log.forbidden}`);
    assert.ok(types(events, 'state').some((event) => event.state === 'connecting'));
  },

  async register_retry() {
    const { ua, clock, events } = await started();
    const refused = { response: { status_code: 401 }, cause: 'Authentication Error' };
    // Un fallimento del trasporto (nessuna risposta) non conta: ritenta JsSIP.
    ua.fire('registrationFailed', { cause: 'Connection Error' });
    clock.advance(10_000);
    assert.equal(ua.registers, 0);
    for (let attempt = 1; attempt <= 10; attempt += 1) {
      ua.fire('registrationFailed', refused);
      clock.advance(2_999);
      assert.equal(ua.registers, attempt - 1, `tentativo ${attempt} prima di 3 s`);
      clock.advance(1);
      assert.equal(ua.registers, attempt, `tentativo ${attempt} dopo 3 s`);
    }
    await flush();
    assert.equal(types(events, 'state').filter((event) => event.state === 'failed').length, 0);
    ua.fire('registrationFailed', refused);
    await flush();
    clock.advance(60_000);
    assert.equal(ua.registers, 10, 'nuovi tentativi dopo il decimo');
    assert.equal(ua.stopped, true, 'UA non fermato');
    const failed = types(events, 'state').filter((event) => event.state === 'failed');
    assert.equal(failed.length, 1);
    assert.equal(failed[0].code, undefined);

    // Una registrazione riuscita azzera il conto.
    const again = await started();
    again.ua.fire('registrationFailed', refused);
    again.clock.advance(3_000);
    again.ua.fire('registered');
    for (let attempt = 1; attempt <= 10; attempt += 1) {
      again.ua.fire('registrationFailed', refused);
      again.clock.advance(3_000);
    }
    assert.equal(again.ua.registers, 11);
    assert.equal(again.ua.stopped, false);
  },

  async busy_486_second_invite() {
    const { handle, ua, events } = await started();
    const first = ua.incoming('101', 'Primo');
    const second = ua.incoming('102', 'Secondo');
    await flush();
    assert.equal(second.terminated && second.terminated.status_code, 486, 'seconda senza 486');
    assert.equal(first.terminated, undefined, 'la prima è stata toccata');
    assert.equal(types(events, 'incoming').length, 1);
    assert.deepEqual(types(events, 'incoming')[0], { type: 'incoming', number: '101', name: 'Primo' });
    // Anche durante la chiamata risposta.
    handle.answer();
    await flush();
    first.fire('accepted');
    const third = ua.incoming('103', '');
    await flush();
    assert.equal(third.terminated && third.terminated.status_code, 486);
    assert.equal(first.terminated, undefined);
    assert.equal(types(events, 'incoming').length, 1);
    // E durante una chiamata in uscita.
    first.fire('ended', { cause: 'Terminated' });
    handle.call('0612345');
    await flush();
    const fourth = ua.incoming('104', '');
    await flush();
    assert.equal(fourth.terminated && fourth.terminated.status_code, 486);
  },

  async ringer_stops() {
    const ringing = (log, clock) =>
      clock.intervals() > 0 || log.oscillators.some((node) => !node.halted);
    const scenarios = {
      risposta: async ({ handle, session }) => {
        handle.answer();
        await flush();
        session.fire('accepted');
      },
      rifiuto: async ({ handle, session }) => {
        handle.reject();
        assert.equal(session.terminated.status_code, 486);
        session.fire('failed', { cause: 'Rejected', originator: 'local' });
      },
      cancel: async ({ session }) => {
        session.fire('failed', { cause: 'Canceled', originator: 'remote' });
      },
      chiusura: async ({ ua }) => {
        ua.fire('disconnected', { code: 1006 });
      },
      stop: async ({ handle }) => {
        handle.stop();
      },
    };
    for (const [name, run] of Object.entries(scenarios)) {
      const env = await started();
      const session = env.ua.incoming('101', 'Anna');
      await flush();
      assert.ok(ringing(env.log, env.clock), `${name}: la suoneria non parte`);
      const oscillators = env.log.oscillators.map((node) => node.frequency.value);
      assert.deepEqual(oscillators.slice(0, 2), [440, 480]);
      await run({ ...env, session });
      await flush();
      assert.ok(!ringing(env.log, env.clock), `${name}: la suoneria continua`);
    }
    // Con l'AudioContext sospeso (avvio automatico): «ringer blocked», poi
    // «ready» al primo clic (resume).
    const env = await started({ audioState: 'suspended' });
    env.ua.incoming('101', '');
    await flush();
    assert.ok(types(env.events, 'ringer').some((event) => event.state === 'blocked'));
    env.config.audioContext.resume();
    await flush();
    assert.equal(types(env.events, 'ringer').at(-1).state, 'ready');
  },

  async stops_on_policy_codes() {
    for (const code of [4401, 4403, 4409, 4410, 1008]) {
      const { ua, events, clock, log } = await started();
      const session = ua.incoming('101', '');
      ua.fire('disconnected', { code, socket: {}, error: false });
      await flush();
      assert.equal(ua.stopped, true, `${code}: ua.stop() mancante`);
      const failed = types(events, 'state').filter((event) => event.state === 'failed');
      assert.deepEqual(failed, [{ type: 'state', state: 'failed', code }], `${code}`);
      ua.fire('registrationFailed', { response: { status_code: 401 } });
      ua.fire('disconnected', { code: 1006 });
      clock.advance(120_000);
      await flush();
      assert.equal(ua.registers, 0, `${code}: nuovo REGISTER`);
      assert.equal(log.uas.length, 1, `${code}: nuovo UA`);
      assert.equal(types(events, 'state').filter((event) => event.state === 'failed').length, 1);
      assert.ok(session.terminated, `${code}: chiamata non chiusa`);
    }
    // Rete: nessun arresto, JsSIP ritenta; l'evento porta il codice.
    const { ua, events } = await started();
    ua.fire('disconnected', { code: 1006 });
    await flush();
    assert.equal(ua.stopped, false);
    assert.deepEqual(types(events, 'state').at(-1), { type: 'state', state: 'connecting', code: 1006 });
  },

  // Revisione finale, I-1: una chiusura di rete durante una chiamata la fa
  // cadere (§15.6). La sessione si chiude e si rilascia, `ended` (`failed`)
  // esce prima di `state: connecting`, e dopo il telefono accetta e fa
  // chiamate di nuovo.
  async disconnect_releases_session() {
    for (const answered of [false, true]) {
      const { handle, ua, events, log, clock } = await started();
      const session = ua.incoming('101', 'Anna');
      await flush();
      if (answered) {
        handle.answer();
        await flush();
        session.fire('accepted');
      }
      ua.fire('disconnected', { code: 1006 });
      await flush();
      const label = answered ? 'risposta' : 'squillo';
      assert.ok(session.terminated, `${label}: sessione non chiusa`);
      assert.equal(ua.stopped, false, `${label}: UA fermato`);
      const ended = events.findIndex((event) => event.type === 'ended');
      const connecting = events.findLastIndex(
        (event) => event.type === 'state' && event.state === 'connecting',
      );
      assert.ok(ended >= 0, `${label}: nessun ended`);
      assert.deepEqual(events[ended], { type: 'ended', cause: 'failed' }, label);
      assert.ok(ended < connecting, `${label}: ended dopo connecting`);
      assert.ok(
        clock.intervals() === 0 && log.oscillators.every((node) => node.halted || answered),
        `${label}: suoneria accesa`,
      );
      // Di nuovo registrato: una chiamata in entrata squilla, una in uscita parte.
      ua.fire('registered');
      const next = ua.incoming('102', '');
      await flush();
      assert.equal(next.terminated, undefined, `${label}: nuovo INVITE rifiutato`);
      assert.equal(types(events, 'incoming').length, 2, `${label}: nessun nuovo incoming`);
      next.fire('failed', { cause: 'Canceled' });
      await flush();
      assert.equal(handle.call('0612345'), true, `${label}: call() rifiutata`);
    }
  },

  async end_causes() {
    const table = [
      ['Busy', 'busy'],
      ['Rejected', 'rejected'],
      ['Unavailable', 'unavailable'],
      ['Request Timeout', 'unavailable'],
      ['No Answer', 'unavailable'],
      ['Not Found', 'not_found'],
      ['Canceled', 'canceled'],
      ['Terminated', 'bye'],
      ['Connection Error', 'failed'],
      ['SIP Failure Code', 'failed'],
      [undefined, 'failed'],
    ];
    for (const [cause, expected] of table) {
      for (const how of ['failed', 'ended']) {
        const { handle, ua, events } = await started();
        handle.call('0612345');
        await flush();
        ua.calls[0].fire(how, { cause });
        await flush();
        assert.deepEqual(types(events, 'ended'), [{ type: 'ended', cause: expected }], `${how} ${cause}`);
      }
    }
  },

  async media_failed() {
    const { handle, ua, events } = await started();
    const session = ua.incoming('101', '');
    await flush();
    handle.answer();
    await flush();
    // ICE fallito prima di `accepted`: nessun evento.
    session.connection.iceConnectionState = 'failed';
    session.connection.fire('iceconnectionstatechange');
    await flush();
    assert.equal(types(events, 'media').length, 0);
    session.connection.iceConnectionState = 'checking';
    session.connection.fire('iceconnectionstatechange');
    session.fire('accepted');
    session.connection.iceConnectionState = 'failed';
    session.connection.fire('iceconnectionstatechange');
    await flush();
    assert.deepEqual(types(events, 'media'), [{ type: 'media', state: 'failed' }]);
    assert.equal(types(events, 'accepted').length, 1);
    assert.equal(typeof types(events, 'accepted')[0].at, 'number');
  },

  async steal_no_auto_retake() {
    const { api, log } = load();
    const first = api.leader('ygg-webphone:acme:u1', false);
    let firstGranted = false;
    let firstLost = false;
    first.granted.then(() => { firstGranted = true; });
    first.lost.then(() => { firstLost = true; });
    await flush();
    assert.ok(firstGranted, 'il primo non ottiene il lock');
    // Una scheda che aspetta senza `steal`.
    const waiting = api.leader('ygg-webphone:acme:u1', false);
    let waitingGranted = false;
    waiting.granted.then(() => { waitingGranted = true; });
    await flush();
    assert.equal(waitingGranted, false);
    // «Usa questa finestra»: steal.
    const second = api.leader('ygg-webphone:acme:u1', true);
    let secondGranted = false;
    let secondLost = false;
    second.granted.then(() => { secondGranted = true; });
    second.lost.then(() => { secondLost = true; });
    await flush();
    assert.ok(firstLost, 'lost non si risolve');
    assert.ok(secondGranted, 'steal non ottiene il lock');
    assert.equal(secondLost, false);
    assert.equal(waitingGranted, false, 'chi aspetta passa avanti a steal');
    const requests = log.lockRequests;
    first.release();
    await flush();
    assert.equal(log.lockRequests, requests, 'nuova richiesta dopo lost');
    assert.equal(waitingGranted, false);
    // Il rilascio di chi lo tiene passa il lock a chi aspetta.
    second.release();
    await flush();
    assert.ok(waitingGranted, 'chi aspetta non lo ottiene dopo il rilascio');
    assert.equal(log.lockRequests, 3);
  },

  async channel_messages_shape() {
    const { api, sandbox } = load();
    const received = [];
    const a = api.channel('ygg-webphone:acme:u1', (message) => received.push(['a', message]));
    const b = api.channel('ygg-webphone:acme:u1', (message) => received.push(['b', message]));
    a.post({ kind: 'state', state: { InCall: { number: '101', name: '', answered_at_ms: 1, muted: false } }, password: 'x' });
    a.post({ kind: 'command', command: 'answer', arg: '1', realm: 'asterisk' });
    a.post({ kind: 'command', command: 'mute', arg: 5 });
    a.post({ kind: 'hello', extra: 1 });
    a.post({ kind: 'other' });
    a.post('testo');
    a.post(null);
    // Un messaggio grezzo da un'altra fonte sul canale passa dallo stesso filtro.
    new sandbox.BroadcastChannel('ygg-webphone:acme:u1').postMessage({ kind: 'state', state: 'Off', user: 'acme-100.web' });
    new sandbox.BroadcastChannel('ygg-webphone:acme:u1').postMessage({ kind: 'nope' });
    await flush();
    const allowed = new Set(['kind', 'state', 'command', 'arg']);
    for (const [, message] of received) {
      for (const key of Object.keys(message)) {
        assert.ok(allowed.has(key), `campo ${key} nel canale`);
      }
    }
    const toB = received.filter(([who]) => who === 'b').map(([, message]) => JSON.parse(JSON.stringify(message)));
    assert.deepEqual(toB, [
      { kind: 'state', state: { InCall: { number: '101', name: '', answered_at_ms: 1, muted: false } } },
      { kind: 'command', command: 'answer', arg: '1' },
      { kind: 'command', command: 'mute' },
      { kind: 'hello' },
      { kind: 'state', state: 'Off' },
    ]);
    assert.equal(received.filter(([who]) => who === 'a').length, 1, 'eco al mittente');
    b.close();
    a.close();
  },

  async no_storage_no_cookie() {
    const env = await started();
    const { handle, ua, log, api } = env;
    // Una sfida con il realm e un messaggio qualunque: nessuna traccia in console.
    const challenge = 'SIP/2.0 401 Unauthorized\r\nWWW-Authenticate: Digest realm="asterisk", nonce="abc"\r\n';
    ua.fire('registrationFailed', { response: { status_code: 401, data: challenge }, cause: 'Authentication Error' });
    ua.fire('newMessage', { request: { data: challenge } });
    ua.fire('registered', { response: { data: challenge } });
    const session = ua.incoming('101', 'Anna');
    await flush();
    handle.answer();
    await flush();
    session.fire('accepted');
    handle.dtmf('1');
    handle.mute(true);
    handle.hangup();
    session.fire('ended', { cause: 'Terminated' });
    handle.call('0612345');
    await flush();
    ua.calls[0].fire('failed', { cause: 'Busy' });
    const devices = JSON.parse(JSON.stringify(await handle.devices()));
    assert.deepEqual(devices, [{ id: 'm1', label: 'Cuffie' }]);
    handle.setMic('m1');
    handle.stop();
    const lock = api.leader('k', false);
    lock.release();
    api.channel('k', () => {}).post({ kind: 'hello' });
    env.clock.advance(60_000);
    await flush();
    assert.deepEqual(log.touched, [], `accessi vietati: ${log.touched}`);
    assert.deepEqual(log.console, [], 'messaggi in console');
    const disable = log.order.indexOf('debug.disable');
    assert.ok(disable >= 0, 'JsSIP.debug.disable() mai chiamato');
    assert.ok(disable < log.order.indexOf('ua'), 'debug.disable() dopo il nuovo UA');
    assert.ok(!log.order.includes('debug.enable'));
    // Microfono negato: nessun UA, evento «mic denied».
    const denied = await started({ mic: 'denied' });
    assert.equal(denied.log.uas.length, 0);
    assert.deepEqual(types(denied.events, 'mic'), [{ type: 'mic', state: 'denied' }]);
  },
};

let passed = 0;
const names = Object.keys(cases);
for (const name of names) {
  try {
    await cases[name]();
    passed += 1;
    console.log(`ok ${name}`);
  } catch (error) {
    console.log(`FAIL ${name}: ${error && error.message ? error.message : error}`);
  }
}
if (passed === names.length) {
  console.log(`OK ${passed}/${names.length}`);
} else {
  console.log(`FAIL ${names.length - passed}/${names.length}`);
  process.exit(1);
}
