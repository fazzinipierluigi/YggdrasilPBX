//! Testi e validazioni della sicurezza (Fase 2, pezzo 7), condivisi con la
//! TUI e con il server: messaggi, etichette, controllo dell'hardening e
//! validazione delle reti. Nessuna dipendenza dal server: si compila anche
//! per il browser. `parse_network` replica `Cidr::parse` del dominio con la
//! sola libreria standard (un test del server li confronta).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Risposta del firewall HTTP: non dice se è un blocco o una regola.
pub const NETWORK_FORBIDDEN: &str = "Accesso non consentito da questa rete";

/// Il blocco manuale di un IP fidato si rifiuta con questo testo.
pub const BAN_TRUSTED_REFUSED: &str = "Questo IP è fidato: non si può bloccare";

/// Rete (o IP) non valida nel campo.
pub const INVALID_NETWORK: &str =
    "Rete non valida: usa un indirizzo IP o una rete CIDR, per esempio 192.168.1.0/24";

/// Più di [`MAX_ALLOWED_NETWORKS`] reti ammesse per un interno.
pub const TOO_MANY_NETWORKS: &str = "Al massimo 20 reti ammesse per interno";

/// IP non valido nel blocco manuale.
pub const INVALID_IP: &str = "Indirizzo IP non valido";

/// Durata del blocco manuale fuori dai limiti.
pub const INVALID_BAN_DURATION: &str = "Durata non valida: da 1 minuto a 30 giorni";

/// Avviso e conferma per l'accesso «solo fidate».
pub const CONFIRM_TRUSTED_ONLY: &str = "Con «solo fidate» chi non è in una rete fidata non potrà più usare questo servizio. Controlla che la tua rete sia nell'elenco: se sbagli, il servizio si può riaprire solo da una rete fidata.";

/// Massimo di «Reti ammesse» di un interno.
pub const MAX_ALLOWED_NETWORKS: usize = 20;

/// Durata di un blocco manuale: da un minuto a 30 giorni.
pub const MANUAL_BAN_MIN_S: u64 = 60;
pub const MANUAL_BAN_MAX_S: u64 = 2_592_000;

/// Modello dell'errore anti-chiusura fuori (`{}`: l'IP della richiesta).
pub const LOCKOUT_TEMPLATE: &str =
    "questa modifica bloccherebbe il tuo accesso da {}; aggiungi prima la tua rete alle fidate";

/// Testo dell'errore anti-chiusura fuori, per l'IP della richiesta.
pub fn lockout_message(ip: &str) -> String {
    LOCKOUT_TEMPLATE.replace("{}", ip)
}

/// Rete già nell'elenco.
pub const DUPLICATE_NETWORK: &str = "Questa rete è già nell'elenco";
/// Nota di una rete più lunga di 200 caratteri.
pub const NOTE_TOO_LONG: &str = "La nota ha al massimo 200 caratteri";
/// Elenco delle reti pieno.
pub const NETWORK_LIST_FULL: &str = "L'elenco può avere al massimo 1000 reti";
/// Zona, servizio, accesso o ambito che non sono nell'elenco.
pub const INVALID_CHOICE: &str = "Scelta non valida: sceglierne una dell'elenco";
/// Etichette dei campi delle impostazioni del rilevamento, uguali nella web
/// e nella TUI (le durate sono in minuti).
pub const THRESHOLD_LABEL: &str = "Soglia";
pub const WINDOW_LABEL: &str = "Finestra (minuti)";
pub const BAN_BASE_LABEL: &str = "Durata del primo blocco (minuti)";
pub const BAN_MAX_LABEL: &str = "Durata massima (minuti)";
pub const RECIDIVE_LABEL: &str = "Memoria delle recidive (minuti)";

/// Impostazioni del rilevamento fuori dai limiti.
pub const INVALID_SETTINGS: &str = "Impostazioni non valide: soglie da 1 a 1000, finestre da 1 a 1440 minuti, durata base da 1 minuto a 7 giorni e non oltre la durata massima, durata massima e memoria delle recidive da 1 ora a 30 giorni";
/// Il controllo non si può eseguire (configurazione non impostata).
pub const CHECK_UNAVAILABLE: &str = "Il controllo non è disponibile: riprova tra poco";

/// Tutti i messaggi della sicurezza che la UI può mostrare (elenco chiuso:
/// confluiscono in `MANAGE_MESSAGES`).
pub const MESSAGES: [&str; 12] = [
    BAN_TRUSTED_REFUSED,
    INVALID_NETWORK,
    TOO_MANY_NETWORKS,
    INVALID_IP,
    INVALID_BAN_DURATION,
    LOCKOUT_TEMPLATE,
    DUPLICATE_NETWORK,
    NOTE_TOO_LONG,
    NETWORK_LIST_FULL,
    INVALID_CHOICE,
    INVALID_SETTINGS,
    CHECK_UNAVAILABLE,
];

/// Zone di una rete: valore e etichetta.
pub const ZONES: [(&str, &str); 2] = [("fidata", "Fidata"), ("bloccata", "Bloccata")];

/// Servizi a cui si limita l'accesso: valore e etichetta.
pub const SERVICES: [(&str, &str); 4] = [
    ("sip", "Telefoni (SIP)"),
    ("web_tenant", "Pannello e REST dei tenant"),
    ("web_piattaforma", "Pannello e REST della piattaforma"),
    ("provisioning", "Provisioning dei telefoni"),
];

/// Sorgente degli eventi del rilevamento dovuti ai token sbagliati
/// dell'API v1, e la sua etichetta nella pagina e nella TUI.
pub const API_SOURCE: &str = "api";
pub const API_SOURCE_LABEL: &str = "API";

/// Chi può usare un servizio: valore e etichetta.
pub const ACCESS: [(&str, &str); 2] = [("tutti", "Tutti"), ("solo_fidate", "Solo reti fidate")];

/// Regole di rilevamento: valore e etichetta.
pub const RULES: [(&str, &str); 5] = [
    ("sip_password", "Password SIP sbagliate"),
    ("sip_scan", "Scansione di account SIP"),
    ("web_login", "Accessi web falliti"),
    ("prov_scan", "Scansione del provisioning"),
    ("manuale", "Blocco manuale"),
];

/// Esiti di un evento: valore e etichetta.
pub const OUTCOMES: [(&str, &str); 6] = [
    ("contato", "Contato"),
    ("ignorato_fidato", "Ignorato: rete fidata"),
    ("ignorato_spento", "Ignorato: regola spenta"),
    ("ignorato_acl", "Ignorato: già escluso dall'ACL"),
    ("ricordato", "Ricordato"),
    ("blocco", "Blocco"),
];

/// Ambiti di un blocco: valore e etichetta.
pub const SCOPES: [(&str, &str); 3] = [
    ("sip", "Telefoni (SIP)"),
    ("web", "Web"),
    ("tutti", "Tutti"),
];

/// Esiti del controllo: valore e etichetta.
pub const CHECK_LEVELS: [(&str, &str); 3] =
    [("ok", "Ok"), ("avviso", "Avviso"), ("errore", "Errore")];

/// Etichetta di un valore di una delle tabelle sopra; il valore stesso se
/// sconosciuto.
pub fn label_of(table: &[(&str, &str)], value: &str) -> String {
    table
        .iter()
        .find(|(candidate, _)| *candidate == value)
        .map_or(value, |(_, label)| label)
        .to_string()
}

/// Titolo e rimedio dei controlli: (id, titolo, rimedio). I primi dieci sono
/// l'elenco del §6 della spec, poi l'ACL troncata (§10.5), i trunk non
/// risolti (§10.3), i backup (§8.6 della spec del backup), il provisioning
/// dei telefoni (§15 della spec del provisioning) e la libreria dei firmware
/// (§16 della spec dei file personalizzati e dei firmware), il SIP cifrato
/// (§19 della spec del SIP su TLS) e il TFTP (§17 della spec del pezzo 5), il portafoglio
/// credenziali (§13 della spec della Fase 5, pezzo 1) e l'isolamento degli
/// script (§26 della spec della Fase 5, pezzo 4).
pub const CHECK_TEXTS: [(u8, &str, &str); 19] = [
    (
        1,
        "Esposizione del pannello web",
        "Metti il pannello dietro un proxy HTTPS (behind_proxy) o attiva direct_tls: su un indirizzo pubblico in HTTP le password viaggiano in chiaro. Con behind_proxy su un indirizzo pubblico, elenca i proxy in trusted_proxies.",
    ),
    (
        2,
        "ARI raggiungibile solo dal loopback",
        "Imposta bindaddr = 127.0.0.1 in http.conf: ARI non deve ascoltare su altri indirizzi.",
    ),
    (
        3,
        "AMI spento",
        "Imposta enabled = no in manager.conf: AstDB passa da ARI e l'AMI non serve.",
    ),
    (
        4,
        "Permessi dei file di configurazione",
        "Togli ogni permesso agli altri utenti (chmod o-rwx) su config.toml, pjsip.conf, ari.conf e security.log.",
    ),
    (
        5,
        "Canale di sicurezza di Asterisk",
        "Verifica che res_security_log sia caricato e che security.log sia leggibile dal servizio: senza, il rilevamento delle intrusioni SIP è cieco.",
    ),
    (
        6,
        "Rilevamento delle intrusioni",
        "Attiva le regole di rilevamento in Sicurezza › Blocchi.",
    ),
    (
        7,
        "Password degli interni",
        "Imposta password di almeno 12 caratteri, diverse dal numero dell'interno (si può rigenerare la password SIP dell'interno).",
    ),
    (
        8,
        "Accesso al pannello di piattaforma",
        "Limita l'accesso del pannello di piattaforma alle sole reti fidate in Sicurezza › Reti.",
    ),
    (
        9,
        "Setup iniziale completato",
        "Completa il wizard di setup: finché la piattaforma non è inizializzata, chiunque lo raggiunga può crearla.",
    ),
    (
        10,
        "Servizio senza privilegi",
        "Avvia il servizio con un utente diverso da root e con NoNewPrivs attivo (NoNewPrivileges=yes in systemd).",
    ),
    (
        11,
        "ACL SIP completa",
        "Ci sono più blocchi attivi di quelli che entrano nell'ACL SIP: i più vecchi restano solo nel database. Togli i blocchi non più necessari o blocca intere reti.",
    ),
    (
        12,
        "Trunk risolti",
        "Alcuni host dei trunk non si risolvono e restano fuori dalle zone fidate: correggi il nome del trunk o il DNS.",
    ),
    (
        13,
        "Backup",
        "Controlla l'ultimo esito nella pagina Backup della piattaforma (spazio libero, MongoDB) ed esegui un backup; salva la chiave di recupero fuori dalla macchina e confermalo nella pagina; la cartella /var/lib/yggdrasil/backups deve avere modo 0700 (chmod 700).",
    ),
    (
        14,
        "Provisioning",
        "Servi il provisioning solo in HTTPS: spegni l'HTTP in chiaro e usa direct_tls o behind_proxy con un certificato valido",
    ),
    (
        15,
        "Firmware",
        "Nella pagina Firmware della piattaforma ricarica i file mancanti o cancella le voci rotte e libera spazio; togli i file .bin senza voce; la cartella /var/lib/yggdrasil/firmware deve avere modo 0700 (chmod 700) e appartenere all'utente del servizio.",
    ),
    (
        16,
        "SIP cifrato",
        "Nella pagina SIP cifrato della piattaforma controlla il certificato: valido, non scaduto, con il nome dell'host SIP dei telefoni; rinnovalo prima della scadenza. Con il TLS spento nessun tenant deve usare cifratura o trasporto TLS; i trunk TLS vogliono l'archivio delle CA di sistema. La chiave sorgente non deve essere leggibile da altri (chmod o-rwx), la cartella tls/ di Asterisk deve avere modo 0700, e l'HTTP in chiaro del provisioning non serve ai telefoni cifrati.",
    ),
    (
        17,
        "TFTP",
        "Nella scheda TFTP della pagina Provisioning della piattaforma controlla la porta: se è occupata cambiala o libera quella in uso (il servizio riprova ogni minuto). Il TFTP risponde solo alle reti fidate: aggiungi la rete dei telefoni alle reti fidate della pagina Sicurezza. I telefoni con linee cifrate (TLS o SRTP) non ricevono la configurazione via TFTP: usano l'HTTPS.",
    ),
    (
        18,
        "Portafoglio credenziali",
        "La chiave del portafoglio sta in vault/master.key nella cartella dei dati (modo 0600, dell'utente del servizio) e fa parte dei backup: senza non si leggono né si sostituiscono i valori delle credenziali. Se manca, ripristinala dal backup con il ripristino del tenant o con yggdrasil restore; se il file ha permessi larghi, correggili con chmod 600 e chown all'utente del servizio. Le credenziali non decifrabili si riparano sostituendone il valore. Fai un backup dopo la prima credenziale: chi ha l'archivio e la chiave di recupero ha anche i segreti.",
    ),
    (
        19,
        "Isolamento degli script",
        "Gli script girano solo isolati con Landlock e seccomp (kernel 5.13 o successivo): non c'è modo di eseguirli senza. Se Landlock non è fra gli LSM attivi, aggiungilo alla riga di comando del kernel (per esempio lsm=landlock,lockdown,yama,integrity,apparmor, partendo dal contenuto di /sys/kernel/security/lsm) e riavvia. Il programma muspell deve stare accanto all'eseguibile del servizio (o nel percorso di [scripts] muspell) ed essere eseguibile: se manca, reinstalla la versione.",
    ),
];

// ------------------------------------------------------ SIP cifrato ----
//
// Fase 3, pezzo 4: SIP su TLS e SRTP. Testi condivisi dalla pagina di
// piattaforma «SIP cifrato», dai moduli di interni, trunk e telefoni e dalla
// TUI. I valori sono quelli serde del dominio.

/// Titolo della pagina di piattaforma e della voce di navigazione.
pub const SIP_TLS_TITLE: &str = "SIP cifrato";
/// Sottotitolo della pagina di piattaforma.
pub const SIP_TLS_SUBTITLE: &str = "Trasporto TLS (porta 5061) e SRTP per telefoni, interni e trunk, con il certificato del server.";
/// Etichetta della cifratura di un interno o di un trunk.
pub const ENCRYPTION_LABEL: &str = "Cifratura";
/// Etichetta del trasporto di un trunk.
pub const TRUNK_TRANSPORT_LABEL: &str = "Trasporto";
/// Trasporti di un trunk: valore ed etichetta.
pub const TRUNK_TRANSPORTS: [(&str, &str); 2] = [("udp", "UDP"), ("tls", "TLS")];
/// Porta SIP in chiaro e porta del TLS: il modulo del trunk passa da una
/// all'altra quando si cambia trasporto e la porta era quella di prima.
pub const SIP_PLAIN_PORT: u16 = 5060;
pub const SIP_TLS_PORT: u16 = 5061;

/// Livelli della cifratura: valore, etichetta e spiegazione.
pub const ENCRYPTION_CHOICES: [(&str, &str, &str); 3] = [
    (
        "nessuna",
        "Nessuna",
        "Il telefono usa il trasporto scelto e il media in chiaro (RTP).",
    ),
    (
        "preferita",
        "Preferita",
        "Il telefono usa TLS con SRTP facoltativo; il centralino accetta anche UDP e TCP e RTP in chiaro.",
    ),
    (
        "obbligatoria",
        "Obbligatoria",
        "Solo TLS e solo SRTP fra telefono e centralino: una registrazione o una chiamata in chiaro è rifiutata. Una chiamata verso un interno o un trunk senza cifratura resta possibile, e quell'altro tratto resta in chiaro.",
    ),
];
/// Nota sotto il campo «Cifratura» di un interno o di un trunk quando il
/// SIP cifrato è spento sulla piattaforma.
pub const TLS_OFF_NOTE: &str = "Il SIP cifrato non è attivo sulla piattaforma: la cifratura si può scegliere solo dopo che l'amministratore della piattaforma lo accende.";
/// Limite dichiarato della cifratura «obbligatoria» (spec, prova di
/// Asterisk): la risposta in chiaro di un telefono non è rifiutata.
pub const MANDATORY_LIMIT_NOTE: &str = "Limite: se un telefono risponde a una chiamata in arrivo senza SRTP, Asterisk non lo rifiuta. La protezione è la configurazione del telefono, che il provisioning scrive con SRTP obbligatorio.";
/// Limite dichiarato del rilevamento: gli handshake TLS falliti non sono nel
/// registro di sicurezza.
pub const HANDSHAKE_LIMIT_NOTE: &str = "Limite: un handshake TLS fallito non arriva al registro di sicurezza di Asterisk, quindi non conta per il blocco automatico.";

/// Etichetta della cifratura dal suo valore serde; il valore se sconosciuto.
pub fn encryption_label(value: &str) -> String {
    ENCRYPTION_CHOICES
        .iter()
        .find(|(candidate, _, _)| *candidate == value)
        .map_or(value, |(_, label, _)| label)
        .to_string()
}

/// Stato, fonte e certificato della pagina di piattaforma.
pub const STATE_LABEL: &str = "Stato";
pub const STATE_ON: &str = "Attivo";
pub const STATE_OFF: &str = "Spento";
pub const SWITCH_LABEL: &str = "SIP cifrato acceso";
pub const SOURCE_LABEL: &str = "Fonte del certificato";
/// Fonti del certificato: valore serde ed etichetta.
pub const SOURCES: [(&str, &str); 2] = [
    ("panel", "Certificato del pannello (direct_tls)"),
    ("dedicated", "Coppia dedicata ([sip_tls] in config.toml)"),
];
pub const CERT_TITLE: &str = "Certificato attivo";
pub const SUBJECT_LABEL: &str = "Soggetto";
pub const ISSUER_LABEL: &str = "Emittente";
pub const SANS_LABEL: &str = "Nomi coperti (SAN)";
pub const VALIDITY_LABEL: &str = "Validità";
pub const FINGERPRINT_LABEL: &str = "Impronta";
pub const INSTALLED_LABEL: &str = "Installato";
pub const NEXT_CHECK_LABEL: &str = "Prossimo controllo";
pub const NO_CERT: &str = "Nessun certificato installato";
/// Giorni rimasti sotto i quali la scadenza è un avviso.
pub const EXPIRY_WARN_DAYS: i64 = 21;
/// Etichetta dei trunk TLS senza archivio delle CA di sistema.
pub const CA_BUNDLE_MISSING: &str = "Archivio delle CA di sistema non trovato: i trunk con trasporto TLS non si possono verificare e restano spenti";
pub const LAST_ERROR_TITLE: &str = "Ultimo errore";
pub const RESTART_PENDING_TITLE: &str = "Riavvio di Asterisk da completare";
pub const RESTART_PENDING_TEXT: &str = "Il SIP cifrato è spento ma Asterisk non è stato riavviato: la porta 5061 può essere ancora aperta. Ripeti lo spegnimento o riavvia Asterisk dalla pagina del sistema.";
pub const REFERENCES_TITLE: &str = "Usato dai tenant";
pub const REFERENCES_NOTE: &str = "Finché un tenant usa il SIP cifrato non si può spegnere: toglilo da interni, telefoni e trunk elencati.";
pub const TENANT_LABEL: &str = "Tenant";
pub const EXTENSIONS_LABEL: &str = "Interni";
pub const PHONES_LABEL: &str = "Telefoni";
pub const TRUNKS_LABEL: &str = "Trunk";
pub const NO_REFERENCES: &str = "Nessun tenant usa il SIP cifrato";
/// Istruzioni senza fonte del certificato.
pub const NO_SOURCE_HELP: &str = "Nessun certificato per il SIP cifrato. In config.toml aggiungi la sezione [sip_tls] con cert_path e key_path (due file PEM che il servizio legge), oppure attiva direct_tls: il certificato del pannello vale anche per il SIP. Poi riavvia il servizio.";
pub const NO_SOURCE_TITLE: &str = "Manca il certificato";

/// Pulsante e conferme.
pub const RELOAD_NOW: &str = "Ricarica ora";
pub const RELOADING: &str = "Ricarica…";
pub const CONFIRM_DISABLE: &str =
    "Spegnere il SIP cifrato? Telefoni, interni e trunk non potranno più usare TLS e SRTP.";
pub const CONFIRM_RESTART: &str = "Per chiudere la porta 5061 Asterisk si riavvia: le chiamate in corso cadono e i telefoni si registrano di nuovo.";
pub const CONFIRM_DISABLE_BUTTON: &str = "Spegni e riavvia Asterisk";
/// Esiti (toast).
pub const ENABLED_TOAST: &str = "SIP cifrato acceso";
pub const DISABLED_TOAST: &str = "SIP cifrato spento";
pub const RELOADED_TOAST: &str = "Certificato controllato";

/// Scadenza in parole: `scade fra 12 giorni`, `scade domani`, `scade oggi`,
/// `scaduto da 3 giorni`.
pub fn expiry_label(days: i64) -> String {
    match days {
        0 => "scade oggi".to_string(),
        1 => "scade domani".to_string(),
        -1 => "scaduto ieri".to_string(),
        d if d > 1 => format!("scade fra {d} giorni"),
        d => format!("scaduto da {} giorni", -d),
    }
}

/// Messaggi dei rifiuti del SIP cifrato (409, 422, 500, 503 della REST), gli
/// stessi della REST di piattaforma e dei moduli. Il motivo di una coppia non
/// valida non passa di qui: è in «Ultimo errore».
pub const NO_SOURCE: &str =
    "Nessun certificato per il SIP cifrato: configura [sip_tls] in config.toml o usa direct_tls";
pub const RESTART_REQUIRED: &str = "Serve il riavvio di Asterisk: le chiamate in corso cadono";
pub const SIP_TLS_IN_USE: &str = "Il SIP cifrato è in uso: togli la cifratura e il trasporto TLS da interni, telefoni e trunk dei tenant elencati";
pub const RESTART_UNCONFIRMED: &str = "Riavvio di Asterisk non confermato: Asterisk resta fermo con la configurazione senza TLS; avvialo dalla pagina del sistema o ripeti lo spegnimento";
pub const GENERATION_FAILED: &str =
    "Rigenerazione della configurazione di Asterisk non riuscita: nulla è cambiato";
pub const APPLY_FAILED: &str = "Ricarica di Asterisk non riuscita: il certificato nuovo è installato ma Asterisk usa ancora il precedente";
pub const INSTALL_FAILED: &str = "Installazione del certificato non riuscita";
pub const PAIR_INVALID: &str =
    "Il certificato non è valido: il motivo è nell'ultimo errore della pagina";
/// Cifratura o trasporto con il SIP cifrato spento.
pub const ENCRYPTION_OFF: &str = "Il SIP cifrato non è attivo sulla piattaforma";
/// Cifratura di un trunk senza il trasporto TLS.
pub const TRUNK_ENCRYPTION_NEEDS_TLS: &str = "La cifratura del trunk richiede il trasporto TLS";
/// Modello di telefono senza SIP cifrato.
pub const MODEL_NO_SECURE_SIP: &str = "Questo modello non supporta il SIP cifrato";
/// Telefono di un interno che non supporta il SIP cifrato (`{}`: il MAC).
pub const PHONE_NO_SECURE_SIP: &str = "Il telefono {} non supporta il SIP cifrato";
pub const INVALID_ENCRYPTION: &str =
    "Cifratura non valida: scegli nessuna, preferita o obbligatoria";
pub const INVALID_TRUNK_TRANSPORT: &str = "Trasporto non valido: UDP o TLS";

/// Messaggi del SIP cifrato che la UI può mostrare (elenco chiuso:
/// confluiscono in `MANAGE_MESSAGES`).
pub const SIP_TLS_MESSAGES: [&str; 14] = [
    NO_SOURCE,
    RESTART_REQUIRED,
    SIP_TLS_IN_USE,
    RESTART_UNCONFIRMED,
    GENERATION_FAILED,
    APPLY_FAILED,
    INSTALL_FAILED,
    PAIR_INVALID,
    ENCRYPTION_OFF,
    TRUNK_ENCRYPTION_NEEDS_TLS,
    MODEL_NO_SECURE_SIP,
    PHONE_NO_SECURE_SIP,
    INVALID_ENCRYPTION,
    INVALID_TRUNK_TRANSPORT,
];

/// Messaggio per l'utente di un rifiuto del dominio sulla cifratura o sul
/// trasporto, dal suo testo; `None` se non è uno di quelli. `PHONE_NO_SECURE_SIP`
/// si riconosce dal suo modello (il MAC è il parametro).
pub fn secure_sip_message(domain_message: &str) -> Option<&'static str> {
    match domain_message {
        ENCRYPTION_OFF => Some(ENCRYPTION_OFF),
        TRUNK_ENCRYPTION_NEEDS_TLS => Some(TRUNK_ENCRYPTION_NEEDS_TLS),
        MODEL_NO_SECURE_SIP => Some(MODEL_NO_SECURE_SIP),
        _ => None,
    }
}

/// Il MAC di un rifiuto «Il telefono {mac} non supporta il SIP cifrato».
pub fn phone_no_secure_sip_mac(domain_message: &str) -> Option<&str> {
    let (prefix, suffix) = PHONE_NO_SECURE_SIP.split_once("{}")?;
    domain_message.strip_prefix(prefix)?.strip_suffix(suffix)
}

/// Rete normalizzata (`a.b.c.d/n` o `x::/n`, bit oltre il prefisso a zero)
/// da un IP singolo (`/32` o `/128`) o da un CIDR. Come `Cidr::parse` del
/// dominio: un `::ffff:a.b.c.d/n` con `n >= 96` è la rete IPv4.
pub fn parse_network(text: &str) -> Result<String, &'static str> {
    let text = text.trim();
    let (addr_text, prefix_text) = match text.split_once('/') {
        Some((addr, prefix)) => (addr, Some(prefix)),
        None => (text, None),
    };
    let addr: IpAddr = addr_text.parse().map_err(|_| INVALID_NETWORK)?;
    let max: u8 = if addr.is_ipv4() { 32 } else { 128 };
    let prefix = match prefix_text {
        None => max,
        Some(digits) => {
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(INVALID_NETWORK);
            }
            digits
                .parse::<u8>()
                .ok()
                .filter(|n| *n <= max)
                .ok_or(INVALID_NETWORK)?
        }
    };
    let (addr, prefix) = match addr {
        IpAddr::V6(v6) if prefix >= 96 => match v6.to_ipv4_mapped() {
            Some(v4) => (IpAddr::V4(v4), prefix - 96),
            None => (addr, prefix),
        },
        _ => (addr, prefix),
    };
    let addr = match addr {
        IpAddr::V4(v4) => {
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - u32::from(prefix))
            };
            IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask))
        }
        IpAddr::V6(v6) => {
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - u32::from(prefix))
            };
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask))
        }
    };
    Ok(format!("{addr}/{prefix}"))
}

/// Le reti di un campo, una per riga (anche separate da virgole o spazi),
/// normalizzate; righe vuote ignorate, duplicati tolti, al massimo
/// [`MAX_ALLOWED_NETWORKS`].
pub fn parse_networks_lines(text: &str) -> Result<Vec<String>, &'static str> {
    let mut networks: Vec<String> = Vec::new();
    for item in text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|item| !item.is_empty())
    {
        let network = parse_network(item)?;
        if !networks.contains(&network) {
            networks.push(network);
        }
    }
    if networks.len() > MAX_ALLOWED_NETWORKS {
        return Err(TOO_MANY_NETWORKS);
    }
    Ok(networks)
}

/// IP del blocco manuale, in testo canonico (`::ffff:a.b.c.d` diventa IPv4).
pub fn parse_ip(text: &str) -> Result<String, &'static str> {
    let ip: IpAddr = text.trim().parse().map_err(|_| INVALID_IP)?;
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    Ok(ip.to_string())
}

/// Durata del blocco manuale in secondi, se è un intero ammesso.
pub fn parse_ban_duration(text: &str) -> Result<u64, &'static str> {
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|seconds| (MANUAL_BAN_MIN_S..=MANUAL_BAN_MAX_S).contains(seconds))
        .ok_or(INVALID_BAN_DURATION)
}

/// Durata in parole: l'unità più grande che la divide esattamente
/// (`1 h`, `2 giorni`, `90 min`, `45 s`).
pub fn duration_label(seconds: u64) -> String {
    const DAY: u64 = 86_400;
    if seconds != 0 && seconds.is_multiple_of(DAY) {
        let days = seconds / DAY;
        return format!("{days} {}", if days == 1 { "giorno" } else { "giorni" });
    }
    if seconds != 0 && seconds.is_multiple_of(3600) {
        return format!("{} h", seconds / 3600);
    }
    if seconds != 0 && seconds.is_multiple_of(60) {
        return format!("{} min", seconds / 60);
    }
    format!("{seconds} s")
}
