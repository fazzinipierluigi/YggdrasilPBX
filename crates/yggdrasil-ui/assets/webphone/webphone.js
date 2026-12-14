/*
 * Telefono nel browser di YggdrasilPBX (Fase 4, pezzo 12b, spec §14.3).
 *
 * Unico punto che tocca JsSIP, WebRTC, Web Audio, Web Locks e
 * BroadcastChannel. Espone `window.YggWebPhone`:
 *
 *   start(config, onEvent) -> handle
 *     config = { wsUrl, uri, contactUri, user, displayName,
 *                registerExpires, micDeviceId?, audioContext? }
 *     eventi (onEvent, sempre dopo il ritorno della chiamata che li causa):
 *       {type:"state", state:"connecting"|"registered"|"failed", code?}
 *       {type:"incoming", number, name}   {type:"ringing"}
 *       {type:"accepted", at}             {type:"ended", cause}
 *       {type:"mic", state:"granted"|"denied"|"missing"}
 *       {type:"ringer", state:"blocked"|"ready"}
 *       {type:"media", state:"failed"}
 *     handle.answer() reject() hangup() call(target) dtmf(tone) mute(on)
 *     handle.setMic(deviceId) devices() -> Promise<[{id, label}]> stop()
 *   leader(name, steal) -> { granted: Promise, lost: Promise, release() }
 *   channel(name, onMessage) -> { post(message), close() }
 *
 * Tutto ciò che lo strato sa arriva da `config`: non legge cookie,
 * `localStorage` né l'URL, non chiama server function, non ascolta
 * `postMessage`. La password SIP è il segnaposto "-": il digest lo firma il
 * proxy del centralino. Nessun messaggio SIP, sfida o configurazione in
 * console (JsSIP.debug spento, Ruling PF11).
 */
(function (root) {
  "use strict";

  /** Nuovi REGISTER dopo un rifiuto (401/403 mentre il centralino ricarica). */
  var REGISTER_RETRIES = 10;
  var REGISTER_RETRY_MS = 3000;
  /** Chiusure del proxy dopo le quali non si ritenta (spec §15.6). */
  var POLICY_CODES = [4401, 4403, 4409, 4410, 1008];
  /** Cause di fine di JsSIP -> elenco chiuso (spec §15.4); le altre: failed. */
  var CAUSES = {
    "Busy": "busy",
    "Rejected": "rejected",
    "Unavailable": "unavailable",
    "Request Timeout": "unavailable",
    "No Answer": "unavailable",
    "Not Found": "not_found",
    "Canceled": "canceled",
    "Terminated": "bye"
  };
  var PC_CONFIG = {
    iceServers: [],
    bundlePolicy: "max-bundle",
    rtcpMuxPolicy: "require"
  };
  /** Suoneria: 440 + 480 Hz, 1 s acceso e 4 s spento. */
  var RING_ON_MS = 1000;
  var RING_PERIOD_MS = 5000;
  var TONES = /^[0-9*#]$/;

  function endCause(cause) {
    return Object.prototype.hasOwnProperty.call(CAUSES, cause) ? CAUSES[cause] : "failed";
  }

  function stopTracks(stream) {
    if (stream) {
      stream.getTracks().forEach(function (track) { track.stop(); });
    }
  }

  function start(config, onEvent) {
    var stopped = false;   // handle.stop(): nessun evento in più
    var halted = false;    // JsSIP fermato dallo strato
    var ua = null;
    var session = null;    // una chiamata per volta (Ruling 10)
    var incoming = false;
    var accepted = false;
    var pending = false;   // getUserMedia di una chiamata in corso
    var local = null;      // microfono della chiamata
    var mic = config.micDeviceId || null;
    var retries = 0;
    var retryTimer = null;
    var ringTimer = null;
    var ringNodes = [];
    var ctx = config.audioContext || null;
    var remote = null;
    var host = String(config.uri).replace(/^sip:[^@]*@/, "");

    function emit(event) {
      Promise.resolve().then(function () {
        if (!stopped) {
          onEvent(event);
        }
      });
    }

    function constraints() {
      return {
        audio: mic ? { deviceId: { exact: mic } } : true,
        video: false
      };
    }

    function media() {
      return navigator.mediaDevices.getUserMedia(constraints()).catch(function (error) {
        // Il microfono ricordato non c'è più: quello predefinito.
        if (mic && error && error.name === "OverconstrainedError") {
          mic = null;
          return navigator.mediaDevices.getUserMedia(constraints());
        }
        throw error;
      });
    }

    function micError(error) {
      var name = error && error.name;
      var missing = name === "NotFoundError" || name === "OverconstrainedError" ||
        name === "NotReadableError";
      emit({ type: "mic", state: missing ? "missing" : "denied" });
    }

    // -------------------------------------------------------- suoneria --

    function ringerState() {
      if (ctx) {
        emit({ type: "ringer", state: ctx.state === "running" ? "ready" : "blocked" });
      }
    }

    function beep() {
      if (!ctx || ctx.state !== "running") {
        return;
      }
      var now = ctx.currentTime;
      var gain = ctx.createGain();
      gain.gain.value = 0.1;
      gain.connect(ctx.destination);
      [440, 480].forEach(function (frequency) {
        var oscillator = ctx.createOscillator();
        oscillator.frequency.value = frequency;
        oscillator.connect(gain);
        oscillator.start(now);
        oscillator.stop(now + RING_ON_MS / 1000);
        ringNodes.push(oscillator);
      });
    }

    function ringStart() {
      ringStop();
      if (!ctx) {
        return;
      }
      if (ctx.state !== "running") {
        emit({ type: "ringer", state: "blocked" });
      }
      beep();
      ringTimer = setInterval(beep, RING_PERIOD_MS);
    }

    function ringStop() {
      if (ringTimer !== null) {
        clearInterval(ringTimer);
        ringTimer = null;
      }
      ringNodes.forEach(function (node) {
        try { node.stop(); } catch (ignored) { /* già fermo */ }
      });
      ringNodes = [];
    }

    if (ctx && typeof ctx.addEventListener === "function") {
      ctx.addEventListener("statechange", function () {
        if (!stopped) {
          ringerState();
        }
      });
    }

    // -------------------------------------------------------- chiamata --

    function release(which) {
      if (which !== session) {
        return;
      }
      session = null;
      incoming = false;
      accepted = false;
      ringStop();
      stopTracks(local);
      local = null;
      if (remote) {
        remote.srcObject = null;
      }
    }

    function watch(connection) {
      if (!connection || connection.__ygg) {
        return;
      }
      connection.__ygg = true;
      connection.addEventListener("track", function (event) {
        if (!remote) {
          remote = new Audio();
          remote.autoplay = true;
        }
        remote.srcObject = event.streams && event.streams[0] ? event.streams[0] : null;
        var playing = remote.play();
        if (playing && typeof playing.catch === "function") {
          playing.catch(function () { /* audio bloccato: si sente al clic */ });
        }
      });
      connection.addEventListener("iceconnectionstatechange", function () {
        if (accepted && connection.iceConnectionState === "failed") {
          emit({ type: "media", state: "failed" });
        }
      });
    }

    function handlers(owner) {
      return {
        peerconnection: function (event) { watch(event.peerconnection); },
        progress: function () {
          if (!owner.incoming) {
            emit({ type: "ringing" });
          }
        },
        accepted: function () {
          if (owner.session === session) {
            accepted = true;
            ringStop();
            emit({ type: "accepted", at: Date.now() });
          }
        },
        ended: function (event) {
          var mine = owner.session === session;
          release(owner.session);
          if (mine) {
            emit({ type: "ended", cause: endCause(event && event.cause) });
          }
        },
        failed: function (event) {
          var mine = owner.session === session;
          release(owner.session);
          if (mine) {
            emit({ type: "ended", cause: endCause(event && event.cause) });
          }
        }
      };
    }

    function onSession(event) {
      if (event.originator !== "remote") {
        return;
      }
      // Una chiamata per volta: la seconda riceve 486, la prima resta.
      if (session || pending || halted) {
        event.session.terminate({ status_code: 486, reason_phrase: "Busy Here" });
        return;
      }
      var owner = { session: event.session, incoming: true };
      var list = handlers(owner);
      Object.keys(list).forEach(function (name) { event.session.on(name, list[name]); });
      session = event.session;
      incoming = true;
      accepted = false;
      var from = event.request && event.request.from;
      ringStart();
      emit({
        type: "incoming",
        number: String((from && from.uri && from.uri.user) || ""),
        name: String((from && from.display_name) || "")
      });
    }

    // ---------------------------------------------------- registrazione --

    function halt(code) {
      halted = true;
      if (retryTimer !== null) {
        clearTimeout(retryTimer);
        retryTimer = null;
      }
      if (session) {
        try { session.terminate(); } catch (ignored) { /* già chiusa */ }
        release(session);
      }
      ringStop();
      if (ua) {
        ua.stop();
      }
      var event = { type: "state", state: "failed" };
      if (code !== undefined) {
        event.code = code;
      }
      emit(event);
    }

    function startUa() {
      if (stopped || halted) {
        return;
      }
      JsSIP.debug.disable();
      ua = new JsSIP.UA({
        sockets: [new JsSIP.WebSocketInterface(config.wsUrl)],
        uri: config.uri,
        contact_uri: config.contactUri,
        authorization_user: config.user,
        password: "-",
        display_name: config.displayName,
        register: true,
        register_expires: config.registerExpires,
        session_timers: false,
        use_preloaded_route: false,
        connection_recovery_min_interval: 2,
        connection_recovery_max_interval: 30
      });
      ua.on("registered", function () {
        if (!halted) {
          retries = 0;
          emit({ type: "state", state: "registered" });
        }
      });
      ua.on("registrationFailed", function (event) {
        // Senza risposta SIP è il trasporto: JsSIP si ricollega e registra.
        if (halted || !event || !event.response) {
          return;
        }
        if (retries < REGISTER_RETRIES) {
          retries += 1;
          retryTimer = setTimeout(function () {
            retryTimer = null;
            if (!halted && !stopped) {
              ua.register();
            }
          }, REGISTER_RETRY_MS);
        } else {
          halt();
        }
      });
      ua.on("disconnected", function (event) {
        if (halted) {
          return;
        }
        var code = event && typeof event.code === "number" ? event.code : 1006;
        if (POLICY_CODES.indexOf(code) >= 0) {
          halt(code);
          return;
        }
        // Una chiamata cade con la connessione (§15.6): JsSIP non chiude la
        // sessione confermata, e senza rilascio il telefono resterebbe
        // occupato (486 e `call()` rifiutata) dopo la nuova registrazione.
        if (session) {
          var gone = session;
          try { gone.terminate(); } catch (ignored) { /* già chiusa */ }
          if (session === gone) {
            release(gone);
            emit({ type: "ended", cause: "failed" });
          }
        }
        ringStop();
        emit({ type: "state", state: "connecting", code: code });
      });
      ua.on("newRTCSession", onSession);
      ua.start();
    }

    // ------------------------------------------------------------ avvio --

    emit({ type: "state", state: "connecting" });
    ringerState();
    media().then(function (stream) {
      stopTracks(stream);
      if (stopped) {
        return;
      }
      emit({ type: "mic", state: "granted" });
      startUa();
    }, function (error) {
      if (!stopped) {
        micError(error);
      }
    });

    // ----------------------------------------------------------- handle --

    return {
      answer: function () {
        if (!session || !incoming || accepted || pending) {
          return;
        }
        var target = session;
        pending = true;
        ringStop();
        media().then(function (stream) {
          pending = false;
          if (target !== session || stopped) {
            stopTracks(stream);
            return;
          }
          local = stream;
          target.answer({
            mediaStream: stream,
            mediaConstraints: { audio: true, video: false },
            pcConfig: PC_CONFIG
          });
          watch(target.connection);
        }, function (error) {
          pending = false;
          micError(error);
          if (target === session) {
            target.terminate({ status_code: 486, reason_phrase: "Busy Here" });
          }
        });
      },
      reject: function () {
        if (session && incoming && !accepted) {
          session.terminate({ status_code: 486, reason_phrase: "Busy Here" });
        }
      },
      hangup: function () {
        if (session) {
          session.terminate();
        }
      },
      call: function (target) {
        if (!ua || halted || session || pending || !/^\+?[0-9*#]{1,32}$/.test(String(target))) {
          return false;
        }
        pending = true;
        media().then(function (stream) {
          pending = false;
          if (stopped || halted || session) {
            stopTracks(stream);
            return;
          }
          local = stream;
          var owner = { session: null, incoming: false };
          var created = ua.call("sip:" + target + "@" + host, {
            mediaStream: stream,
            mediaConstraints: { audio: true, video: false },
            pcConfig: PC_CONFIG,
            eventHandlers: handlers(owner)
          });
          owner.session = created;
          session = created;
          incoming = false;
          accepted = false;
          watch(created.connection);
        }, function (error) {
          pending = false;
          micError(error);
          emit({ type: "ended", cause: "failed" });
        });
        return true;
      },
      dtmf: function (tone) {
        if (session && accepted && TONES.test(String(tone))) {
          session.sendDTMF(String(tone), { transportType: "RFC2833" });
        }
      },
      mute: function (on) {
        // Solo locale: la traccia del microfono si spegne, nessuna
        // rinegoziazione.
        if (local) {
          local.getAudioTracks().forEach(function (track) { track.enabled = !on; });
        }
      },
      setMic: function (deviceId) {
        mic = deviceId ? String(deviceId) : null;
      },
      devices: function () {
        return navigator.mediaDevices.enumerateDevices().then(function (list) {
          return list.filter(function (device) {
            return device.kind === "audioinput";
          }).map(function (device) {
            return { id: device.deviceId, label: device.label };
          });
        });
      },
      stop: function () {
        if (stopped) {
          return;
        }
        stopped = true;
        halted = true;
        if (retryTimer !== null) {
          clearTimeout(retryTimer);
          retryTimer = null;
        }
        if (session) {
          try { session.terminate(); } catch (ignored) { /* già chiusa */ }
          release(session);
        }
        ringStop();
        stopTracks(local);
        local = null;
        if (ua) {
          ua.stop();
        }
      }
    };
  }

  /**
   * Lock Web Locks `name`: `granted` quando la scheda lo ottiene, `lost` se
   * un'altra lo ruba (`steal`, solo da «Attiva» e «Usa questa finestra»).
   * Nessuna nuova richiesta dopo `lost`.
   */
  function leader(name, steal) {
    var grant;
    var lose;
    var free;
    var granted = new Promise(function (resolve) { grant = resolve; });
    var lost = new Promise(function (resolve) { lose = resolve; });
    var held = new Promise(function (resolve) { free = resolve; });
    navigator.locks.request(String(name), { steal: !!steal }, function () {
      grant();
      return held;
    }).then(function () { /* rilasciato da questa scheda */ }, function () {
      lose();
    });
    return {
      granted: granted,
      lost: lost,
      release: function () { free(); }
    };
  }

  /** Solo `kind`, `state`, `command` e `arg`: nient'altro passa. */
  function clean(message) {
    if (!message || typeof message !== "object") {
      return null;
    }
    if (message.kind === "hello") {
      return { kind: "hello" };
    }
    if (message.kind === "state" && message.state !== undefined && message.state !== null) {
      return { kind: "state", state: message.state };
    }
    if (message.kind === "command" && typeof message.command === "string") {
      var command = { kind: "command", command: message.command };
      if (typeof message.arg === "string") {
        command.arg = message.arg;
      }
      return command;
    }
    return null;
  }

  /** `BroadcastChannel` `name` fra le schede del pannello. */
  function channel(name, onMessage) {
    var broadcast = new BroadcastChannel(String(name));
    broadcast.onmessage = function (event) {
      var message = clean(event.data);
      if (message) {
        onMessage(message);
      }
    };
    return {
      post: function (message) {
        var cleaned = clean(message);
        if (cleaned) {
          broadcast.postMessage(cleaned);
        }
      },
      close: function () { broadcast.close(); }
    };
  }

  root.YggWebPhone = Object.freeze({ start: start, leader: leader, channel: channel });
}(typeof window !== "undefined" ? window : globalThis));
