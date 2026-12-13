// Script d'avvio della pagina della documentazione dell'API v1 (spec Fase 4,
// pezzo 8b, §11.4). Gira prima del bundle di Scalar: la pagina lo carica
// subito prima, senza `async` né `defer`.
//
// 1. Tema: come lo script iniziale del pannello (`THEME_INIT_SCRIPT`), la
//    scelta in `localStorage["yggdrasil-tema"]`, altrimenti la preferenza di
//    sistema; classe `dark` su `<html>`.
// 2. Richieste senza cookie: `fetch` manda sempre `credentials: "omit"`,
//    anche quando riceve un `Request`; `XMLHttpRequest`, `WebSocket` e
//    `sendBeacon` rifiutano (per la stessa origine manderebbero i cookie del
//    pannello). Le prove della pagina portano solo il Bearer scritto a mano.
// 3. Avvio di Scalar a `DOMContentLoaded` con la configurazione sotto.
(function () {
  "use strict";

  // 1. Tema.
  var dark = false;
  try {
    var saved = localStorage.getItem("yggdrasil-tema");
    dark = saved ? saved === "scuro" : matchMedia("(prefers-color-scheme: dark)").matches;
  } catch (e) {
    // localStorage bloccato: resta il tema chiaro, come nel pannello.
  }
  document.documentElement.classList.toggle("dark", dark);

  // zod (dentro il bundle) prova `Function("")` per compilare i validatori:
  // con `jitless` non lo fa, e la CSP senza 'unsafe-eval' non registra
  // violazioni.
  globalThis.__zod_globalConfig = Object.assign(globalThis.__zod_globalConfig || {}, {
    jitless: true,
  });

  // 2. Richieste senza cookie. Un `init` con `credentials` vince anche sul
  // `Request` passato come primo argomento.
  var originalFetch = window.fetch.bind(window);
  window.fetch = function (input, init) {
    return originalFetch(input, Object.assign({}, init, { credentials: "omit" }));
  };
  XMLHttpRequest.prototype.send = function () {
    throw new Error("XMLHttpRequest disattivato nella pagina della documentazione");
  };
  window.WebSocket = function () {
    throw new Error("WebSocket disattivato nella pagina della documentazione");
  };
  if (navigator.sendBeacon) {
    navigator.sendBeacon = function () {
      return false;
    };
  }

  // 3. Avvio.
  document.addEventListener("DOMContentLoaded", function () {
    // Opzioni di @scalar/api-reference 1.88.0 che toccano la rete, con il
    // valore scelto:
    // - url: "/api/v1/openapi.json", stessa origine;
    // - URL del proxy delle prove: chiave assente, di proposito non scritta
    //   nemmeno qui (il test la cerca); senza, le prove vanno dirette e il
    //   proxy predefinito di Scalar vale solo per il layout «web» del client,
    //   non per questa pagina;
    // - proxy (deprecata): assente;
    // - servers: la sola origine della pagina;
    // - customFetch / fetch: assenti, si usa il `fetch` sopra;
    // - pluginUrls / plugins: assenti (nessun `import()` di moduli);
    // - externalUrls (dashboard, registro, proxy e API di Scalar):
    //   lasciati ai predefiniti, li usano solo agente, MCP e condivisione,
    //   spenti qui; la CSP (connect-src 'self') li blocca comunque;
    // - agent: disabled: true (assistente di Scalar, api.scalar.com);
    // - mcp: disabled: true (registro di Scalar);
    // - telemetry: false;
    // - hideClientButton: true (apre client.scalar.com);
    // - showDeveloperTools: "never";
    // - withDefaultFonts: false (in 1.88.0 non carica più font; Inter
    //   arriva da /fonts/ col tema);
    // - persistAuth: false (il token resta nella memoria della pagina, mai in
    //   localStorage); persistSelectedClient: false;
    // - oauth2RedirectUri, trustedLocalOrigins, favicon, metaData: assenti.
    Scalar.createApiReference("#app", {
      url: "/api/v1/openapi.json",
      servers: [{ url: location.origin, description: "Questo centralino" }],
      authentication: { preferredSecurityScheme: "bearer" },
      persistAuth: false,
      persistSelectedClient: false,
      withDefaultFonts: false,
      theme: "none",
      darkMode: dark,
      forceDarkModeState: dark ? "dark" : "light",
      hideDarkModeToggle: true,
      hideClientButton: true,
      showDeveloperTools: "never",
      telemetry: false,
      agent: { disabled: true },
      mcp: { disabled: true },
    });
  });
})();
