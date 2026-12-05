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
/// (§19 della spec del SIP su TLS).
pub const CHECK_TEXTS: [(u8, &str, &str); 16] = [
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
];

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
