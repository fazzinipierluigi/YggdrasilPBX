//! Generazione della configurazione Asterisk (`pjsip.conf`, `extensions.conf`,
//! `queues.conf`) per l'intera piattaforma: itera tutti i tenant attivi e
//! scrive, per ciascuno, sezioni qualificate `{tenant_slug}-{identificatore}`
//! e un context dialplan `tenant-{slug}`. Questo è il meccanismo di
//! isolamento multi-tenant su un Asterisk condiviso: due tenant con lo
//! stesso numero di interno producono sezioni PJSIP e dialplan distinte
//! (vedi i test in `tests/config_gen.rs`, in particolare
//! `generate_config_isolates_same_extension_number_across_tenants`).
//! Un numero usato sia da un interno sia da una coda produce un solo `exten`,
//! quello dell'interno, e un `warn` nel log.
//! Per le chiamate (Fase 1) si aggiungono:
//! - `[global]` con l'ordine di identificazione `line,username,ip`;
//! - il trasporto TCP e i codec `alaw,ulaw`;
//! - `line` sulle registrazioni dei trunk e `identify` solo per i trunk per
//!   IP con un host che nessun altro trunk della piattaforma usa;
//! - un context `tenant-{slug}-out_{priorità}` per rotta in uscita e un
//!   context `from-trunk-{slug}-{trunk}` per trunk;
//! - i marcatori del registro chiamate, `UserEvent(YggStep,kind: …)`
//!   all'ingresso di ogni rotta (in entrata e in uscita) e prima di ogni
//!   `Queue()`: ARI li consegna come `ChannelUserevent` al collettore del
//!   registro. I parametri sono solo nomi validati e il DID filtrato.
//!
//! Nomi generati e collisioni fra tenant: lo slug può contenere `-` ma non
//! `_`; gli identificatori (interni, trunk, code) possono contenere `_` ma
//! non `-`. Quindi `{slug}-{id}` e `from-trunk-{slug}-{trunk}` si
//! scompongono in modo univoco all'ultimo `-`, e `tenant-{slug}-out_{n}`
//! (l'unico nome con `_` fuori dall'identificatore) non coincide mai con
//! `tenant-{altro slug}`: con `-out-{n}` lo slug `acme-out-1` prendeva il
//! context della rotta 1 di `acme`.
//!
//! Solo i trunk `ip` approvati dalla piattaforma (`TrunkApproval::Approved`)
//! sono generati; quelli in attesa o rifiutati sono saltati con un `warn`.
//! I valori letti da MongoDB passano di nuovo dai validatori: trunk con host
//! non valido, rotte orfane (trunk o destinazione cancellati nel frattempo)
//! o con valori non validi sono saltati con un `warn`, i CallerID non validi
//! ignorati.
//! I tre file sono sostituiti in modo atomico (temporaneo + rename) e la generazione è serializzata nel processo; non c'è rollback tra i file.

use crate::error::TelephonyError;
use crate::extension::{Extension, list_extensions};
use crate::queue::{Queue, list_queues};
use crate::route::{
    DestinationKind, InboundRoute, OutboundRoute, list_inbound_routes, list_outbound_routes,
};
use crate::trunk::{Trunk, TrunkApproval, TrunkAuthMode, list_trunks};
use crate::validation::{
    validate_caller_id, validate_config_value, validate_did, validate_identifier, validate_pattern,
    validate_prepend,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use yggdrasil_db::{MongoContext, TenantSlug};

/// Scrive `contents` in `path` in modo atomico: scrive un file temporaneo
/// nella stessa directory (`.{nome}.tmp`), lo sincronizza su disco e lo
/// rinomina sul nome finale. Chi legge `path` vede sempre il file precedente
/// intero o quello nuovo intero, mai un file troncato; un crash a metà lascia
/// intatto il file precedente.
///
/// `mode`: se `Some`, il temporaneo nasce con quei permessi e, se esisteva già
/// (residuo di un crash) con permessi diversi, viene riportato a quei
/// permessi PRIMA di scriverci il contenuto. Usato a `0o600` per i file che
/// contengono segreti SIP: il file finale non è mai esposto con permessi più
/// ampi. Se `None`, valgono i permessi di default del processo.
///
/// In caso di errore il temporaneo viene rimosso e il file finale non cambia.
fn write_atomic(path: &Path, contents: &str, mode: Option<u32>) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "percorso di configurazione senza nome di file",
        )
    })?;
    let tmp_path = path.with_file_name(format!(".{}.tmp", file_name.to_string_lossy()));

    let write_and_rename = || -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        if let Some(mode) = mode {
            options.mode(mode);
        }
        let mut file = options.open(&tmp_path)?;
        if let Some(mode) = mode {
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp_path, path)
    };

    let result = write_and_rename();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// Serializza `generate_config` nel processo. Tutti i tenant condividono la
/// stessa directory di configurazione e gli stessi tre file: senza lock due
/// rigenerazioni simultanee (richieste CRUD concorrenti) userebbero gli
/// stessi file temporanei e potrebbero scrivere dati letti prima di quelli di
/// un'altra. Il lock copre anche la lettura da MongoDB, così l'ultima
/// scrittura contiene sempre i dati più recenti.
static GENERATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Inizio di `pjsip.conf`. Ordine di identificazione delle richieste in
/// entrata:
/// - `line`: chiamate da un provider su cui ci si registra, riconosciute dal
///   parametro `line` del Contact registrato (uno per registrazione, quindi
///   distinto anche se più tenant usano lo stesso provider);
/// - `username`: telefoni degli interni (`identify_by = username`);
/// - `ip`: trunk per IP (`identify_by = ip` e una sezione `identify`).
///
/// Nessun endpoint `anonymous`: una richiesta non identificata riceve
/// 401/403 e non entra in nessun context. Trasporti UDP e TCP.
fn pjsip_header() -> String {
    "[global]\n\
     type = global\n\
     endpoint_identifier_order = line,username,ip\n\n\
     [transport-udp]\n\
     type = transport\n\
     protocol = udp\n\
     bind = 0.0.0.0:5060\n\n\
     [transport-tcp]\n\
     type = transport\n\
     protocol = tcp\n\
     bind = 0.0.0.0:5060\n\n"
        .to_string()
}

/// Riga `callerid` di un interno. Il nome è testo libero non validato alla
/// scrittura: se contiene caratteri che spezzerebbero la riga o la sintassi
/// `"nome" <numero>` resta solo il numero.
fn extension_callerid(extension: &Extension) -> String {
    let name = extension.display_name.as_str();
    if validate_config_value(name).is_ok() && !name.contains(['"', '<', '>']) {
        format!("callerid = \"{name}\" <{}>\n", extension.number)
    } else {
        format!("callerid = <{}>\n", extension.number)
    }
}

/// Sezioni endpoint, auth e aor di un interno. `direct_media = no` (anche
/// sui trunk): l'RTP passa sempre da Asterisk, che altrimenti con una
/// re-INVITE a ciascun lato lo farebbe scorrere direttamente fra telefoni e
/// provider, su reti che fra loro non si raggiungono. Il CallerID in uscita
/// dell'interno, se c'è, diventa la variabile di canale `YGG_OUT_CID` letta
/// dai context delle rotte in uscita.
///
/// NAT dei telefoni: `rtp_symmetric` (l'RTP torna all'indirizzo da cui
/// arriva), `force_rport` (le risposte SIP alla porta sorgente) e
/// `rewrite_contact` (il Contact registrato diventa l'indirizzo visto da
/// Asterisk, non quello privato del telefono).
///
/// `rtp_timeout = 120` e `rtp_timeout_hold = 600` (anche sui trunk): un
/// telefono o un provider spariti senza BYE non lasciano il canale aperto
/// per sempre.
fn pjsip_extension(slug: &str, extension: &Extension) -> String {
    let qualified = format!("{slug}-{}", extension.number);
    let mut set_var = String::new();
    if let Some(caller_id) = &extension.outbound_caller_id {
        if validate_caller_id(caller_id).is_ok() {
            set_var = format!("set_var = YGG_OUT_CID={caller_id}\n");
        } else {
            tracing::warn!(
                "tenant {slug}: CallerID in uscita '{}' dell'interno {} non valido; ignorato",
                caller_id.escape_debug(),
                extension.number
            );
        }
    }
    format!(
        "[{qualified}]\n\
         type = endpoint\n\
         context = tenant-{slug}\n\
         disallow = all\n\
         allow = alaw,ulaw\n\
         direct_media = no\n\
         rtp_timeout = 120\n\
         rtp_timeout_hold = 600\n\
         rtp_symmetric = yes\n\
         force_rport = yes\n\
         rewrite_contact = yes\n\
         identify_by = username\n\
         {callerid}\
         {set_var}\
         auth = {qualified}\n\
         aors = {qualified}\n\n\
         [{qualified}]\n\
         type = auth\n\
         auth_type = userpass\n\
         username = {username}\n\
         password = {password}\n\n\
         [{qualified}]\n\
         type = aor\n\
         max_contacts = 1\n\n",
        callerid = extension_callerid(extension),
        username = extension.sip_username,
        password = extension.sip_password,
    )
}

/// Host come compare in un URI SIP: un IPv6 va fra parentesi quadre.
fn uri_host(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// Chiave con cui confrontare gli host dei trunk: un IP nella sua forma
/// canonica (`2001:db8:0::1` e `2001:db8::1` sono lo stesso indirizzo), un
/// nome in minuscolo (i nomi DNS non distinguono maiuscole e minuscole).
pub(crate) fn host_key(host: &str) -> String {
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) => host.to_ascii_lowercase(),
    }
}

/// Sezioni di un trunk.
/// - `Registration`: registration e auth come in Fase 0, con `line = yes`
///   ed `endpoint`, così le chiamate in entrata sono riconosciute dalla
///   registrazione e non dall'host (che più tenant possono condividere).
///   L'endpoint si autentica anche sulle chiamate in uscita e presenta
///   l'utente del provider nel From.
/// - `Ip`: nessuna registration né auth; una sezione `identify` con
///   `match = {host}` solo se `identify` è vero, cioè se nessun altro trunk
///   della piattaforma ha lo stesso host.
///
/// In entrambi i casi `identify_by = ip`: un From che porta il nome
/// dell'endpoint del trunk non lo identifica via username.
fn pjsip_trunk(slug: &str, trunk: &Trunk, identify: bool) -> String {
    let qualified = format!("{slug}-{}", trunk.name);
    let host = &trunk.host;
    let uri_host = uri_host(host);
    let port = trunk.port;
    let mut out = String::new();
    let mut endpoint_extra = String::new();
    if trunk.auth_mode == TrunkAuthMode::Registration {
        out.push_str(&format!(
            "[{qualified}]\n\
             type = registration\n\
             outbound_auth = {qualified}\n\
             server_uri = sip:{uri_host}:{port}\n\
             client_uri = sip:{username}@{uri_host}:{port}\n\
             line = yes\n\
             endpoint = {qualified}\n\n\
             [{qualified}]\n\
             type = auth\n\
             auth_type = userpass\n\
             username = {username}\n\
             password = {password}\n\n",
            username = trunk.username,
            password = trunk.password,
        ));
        endpoint_extra = format!(
            "outbound_auth = {qualified}\n\
             from_user = {username}\n\
             from_domain = {uri_host}\n\
             send_pai = yes\n\
             trust_id_outbound = yes\n",
            username = trunk.username,
        );
    }
    out.push_str(&format!(
        "[{qualified}]\n\
         type = aor\n\
         contact = sip:{uri_host}:{port}\n\n\
         [{qualified}]\n\
         type = endpoint\n\
         context = from-trunk-{slug}-{name}\n\
         disallow = all\n\
         allow = alaw,ulaw\n\
         direct_media = no\n\
         rtp_timeout = 120\n\
         rtp_timeout_hold = 600\n\
         identify_by = ip\n\
         {endpoint_extra}\
         aors = {qualified}\n\n",
        name = trunk.name,
    ));
    if identify {
        out.push_str(&format!(
            "[{qualified}]\n\
             type = identify\n\
             endpoint = {qualified}\n\
             match = {host}\n\n"
        ));
    }
    out
}

/// CallerID di ripiego di una rotta in uscita, se quello dell'interno manca:
/// quello della rotta, poi quello del trunk, altrimenti il numero del
/// chiamante ridotto a cifre e `+` (è un dato del chiamante dentro
/// l'argomento di `Set`, vedi `outbound_route_context`). Un CallerID non
/// valido è ignorato con un `warn` che dice da dove viene.
fn caller_id_fallback(slug: &str, route: &OutboundRoute, trunk: &Trunk) -> String {
    let candidates = [
        ("della rotta", &route.name, &route.caller_id),
        ("del trunk", &trunk.name, &trunk.caller_id),
    ];
    for (source, name, caller_id) in candidates {
        let Some(caller_id) = caller_id else {
            continue;
        };
        if validate_caller_id(caller_id).is_ok() {
            return caller_id.clone();
        }
        tracing::warn!(
            "tenant {slug}: CallerID '{}' {source} {name} non valido; ignorato",
            caller_id.escape_debug()
        );
    }
    "${FILTER(0123456789+,${CALLERID(num)})}".to_string()
}

/// Context `tenant-{slug}-out_{priorità}` di una rotta in uscita, oppure
/// `None` (con un `warn`) se la rotta è orfana o ha valori non validi.
///
/// Il numero composto è un dato del chiamante: nell'argomento di `Dial`
/// passa da `FILTER` con le sole cifre, `*`, `#` e `+`. Senza, con un
/// pattern come `_0X.` un interno che compone `01&PJSIP/altro-100` farebbe
/// squillare anche un endpoint di un altro tenant (`&` separa le
/// destinazioni di `Dial`).
fn outbound_route_context(slug: &str, route: &OutboundRoute, trunks: &[Trunk]) -> Option<String> {
    let Some(trunk) = trunks.iter().find(|trunk| trunk.name == route.trunk) else {
        tracing::warn!(
            "tenant {slug}: la rotta in uscita {} usa il trunk {}, inesistente, non valido o non approvato; saltata",
            route.name,
            route.trunk
        );
        return None;
    };
    if validate_pattern(&route.pattern).is_err()
        || validate_prepend(&route.prepend).is_err()
        || validate_identifier(&route.name).is_err()
    {
        tracing::warn!(
            "tenant {slug}: la rotta in uscita {} ha nome, pattern o prefisso non validi; saltata",
            route.name.escape_debug()
        );
        return None;
    }
    let fallback = caller_id_fallback(slug, route, trunk);
    Some(format!(
        "[tenant-{slug}-out_{priority}]\n\
         exten => {pattern},1,UserEvent(YggStep,kind: outbound_route,route: {name},trunk: {trunk})\n\
         same => n,Set(CALLERID(num)=${{IF($[\"${{YGG_OUT_CID}}\"!=\"\"]?${{YGG_OUT_CID}}:{fallback})}})\n\
         same => n,Dial(PJSIP/{prepend}${{FILTER(0123456789*#+,${{EXTEN:{strip}}})}}@{slug}-{trunk})\n\
         same => n,Hangup()\n\n",
        priority = route.priority,
        pattern = route.pattern,
        prepend = route.prepend,
        strip = route.strip,
        name = route.name,
        trunk = trunk.name,
    ))
}

/// Marcatore del registro chiamate prima di `Queue()`: `ChannelUserevent`
/// di ARI con `kind: queue` e il numero (già validato) della coda.
fn queue_marker(number: &str) -> String {
    format!("UserEvent(YggStep,kind: queue,queue: {number})")
}

/// Context `from-trunk-{slug}-{trunk}`, in quest'ordine:
/// - i DID esatti;
/// - `any` come `_[+0-9].` e, se c'è, anche `s`: con la registrazione il
///   provider può chiamare la Request-URI senza numero;
/// - `h` che chiude subito con `Hangup()` (la causa del riaggancio resta
///   quella vera): senza `h` il ramo finale lo prenderebbe a ogni
///   riaggancio, e con un `h` di una sola priorità che non chiude Asterisk
///   cerca la priorità 2 nel ramo finale ed esegue `Hangup(1)`, che
///   sovrascrive la causa (visto su Asterisk 22.11);
/// - il ramo finale, che prende qualunque altra cosa (`s` senza `any`, DID
///   di un carattere o con `*` e `#`), la registra e chiude. Il DID (`!`
///   prende qualunque carattere) arriva nel messaggio solo filtrato.
///
/// Le rotte con destinazione inesistente o valori non validi sono saltate
/// con un `warn`.
fn inbound_trunk_context(
    slug: &str,
    trunk: &Trunk,
    routes: &[InboundRoute],
    extension_numbers: &HashSet<&str>,
    queue_numbers: &HashSet<&str>,
) -> String {
    let mut exact = String::new();
    let mut any = String::new();
    for route in routes.iter().filter(|route| route.trunk == trunk.name) {
        let number = route.destination.number.as_str();
        if validate_did(&route.did).is_err()
            || validate_identifier(number).is_err()
            || validate_identifier(&route.name).is_err()
        {
            tracing::warn!(
                "tenant {slug}: la rotta in entrata {} ha nome, DID o destinazione non validi; saltata",
                route.name.escape_debug()
            );
            continue;
        }
        let (exists, target) = match route.destination.kind {
            DestinationKind::Extension => (
                extension_numbers.contains(number),
                format!("Dial(PJSIP/{slug}-{number})"),
            ),
            DestinationKind::Queue => (
                queue_numbers.contains(number),
                format!("{}\nsame => n,Queue({slug}-{number})", queue_marker(number)),
            ),
        };
        if !exists {
            tracing::warn!(
                "tenant {slug}: la rotta in entrata {} punta a {} {number} inesistente; saltata",
                route.name,
                route.destination.kind.as_storage_str()
            );
            continue;
        }
        // Marcatore del registro chiamate: il DID arriva filtrato, il resto
        // sono nomi già validati.
        let marker = format!(
            "UserEvent(YggStep,kind: inbound_route,route: {},trunk: {},did: ${{FILTER(0-9+,${{EXTEN}})}})",
            route.name, trunk.name
        );
        if route.did == "any" {
            any.push_str(&format!(
                "exten => _[+0-9].,1,{marker}\n\
                 same => n,{target}\n\
                 exten => s,1,{marker}\n\
                 same => n,{target}\n"
            ));
        } else {
            exact.push_str(&format!(
                "exten => {},1,{marker}\nsame => n,{target}\n",
                route.did
            ));
        }
    }
    format!(
        "[from-trunk-{slug}-{name}]\n\
         {exact}\
         {any}\
         exten => h,1,Hangup()\n\
         exten => _[+0-9a-zA-Z*#]!,1,Log(NOTICE,tenant {slug}: DID ${{FILTER(0-9a-zA-Z+*#,${{EXTEN}})}} senza rotta sul trunk {name})\n\
         same => n,Hangup(1)\n\n",
        name = trunk.name,
    )
}

/// Dati di un tenant letti da MongoDB. I trunk `ip` non approvati dalla
/// piattaforma e quelli con host non valido (anche un nome per un trunk
/// `ip`) sono già esclusi (con un `warn`): le rotte che li usano diventano
/// orfane, e i trunk esclusi non contano fra gli host condivisi.
struct TenantData {
    slug: TenantSlug,
    extensions: Vec<Extension>,
    trunks: Vec<Trunk>,
    queues: Vec<Queue>,
    outbound_routes: Vec<OutboundRoute>,
    inbound_routes: Vec<InboundRoute>,
}

async fn load_tenant(mongo: &MongoContext, slug: TenantSlug) -> Result<TenantData, TelephonyError> {
    let db = mongo.tenant(&slug);
    let mut trunks = list_trunks(&db).await?;
    trunks.retain(|trunk| {
        // Il nome entra nei context, nelle sezioni e nei marcatori del
        // registro chiamate (`UserEvent`, dove `,` e `)` separano i parametri).
        if validate_identifier(&trunk.name).is_err() {
            tracing::warn!(
                "tenant {}: il trunk {} ha un nome non valido; saltato",
                slug.as_str(),
                trunk.name.escape_debug()
            );
            return false;
        }
        if trunk.auth_mode == TrunkAuthMode::Ip && trunk.approval != Some(TrunkApproval::Approved) {
            tracing::warn!(
                "tenant {}: il trunk per IP {} non è approvato dalla piattaforma; saltato",
                slug.as_str(),
                trunk.name
            );
            return false;
        }
        let valid = crate::trunk::validate_trunk_host(&trunk.host, trunk.auth_mode).is_ok();
        if !valid {
            tracing::warn!(
                "tenant {}: il trunk {} ha un host non valido ('{}'); saltato",
                slug.as_str(),
                trunk.name,
                trunk.host.escape_debug()
            );
        }
        valid
    });
    // Il numero della coda entra in `queues.conf`, nel dialplan e nei
    // marcatori del registro chiamate.
    let mut queues = list_queues(&db).await?;
    queues.retain(|queue| {
        let valid = validate_identifier(&queue.number).is_ok();
        if !valid {
            tracing::warn!(
                "tenant {}: la coda {} ha un numero non valido; saltata",
                slug.as_str(),
                queue.number.escape_debug()
            );
        }
        valid
    });
    Ok(TenantData {
        extensions: list_extensions(&db).await?,
        trunks,
        queues,
        outbound_routes: list_outbound_routes(&db).await?,
        inbound_routes: list_inbound_routes(&db).await?,
        slug,
    })
}

pub async fn generate_config(
    mongo: &MongoContext,
    config_dir: &Path,
) -> Result<(), TelephonyError> {
    let _guard = GENERATE_LOCK.lock().await;
    let mut tenants = Vec::new();
    for tenant in yggdrasil_db::list_active_tenants(mongo).await? {
        tenants.push(load_tenant(mongo, TenantSlug::parse(&tenant.slug)?).await?);
    }

    // Host di tutti i trunk della piattaforma. Due `identify` con lo
    // stesso `match` farebbero vincere sempre il primo trunk, anche di un
    // altro tenant: per un host ripetuto non se ne scrive nessuna.
    // Si contano i trunk di ogni modalità: anche un trunk con registrazione
    // sullo stesso host esclude la identify, altrimenti le INVITE del suo
    // provider senza `;line=` finirebbero al trunk per IP.
    let mut trunk_hosts: HashMap<String, usize> = HashMap::new();
    for tenant in &tenants {
        for trunk in &tenant.trunks {
            *trunk_hosts.entry(host_key(&trunk.host)).or_default() += 1;
        }
    }

    let mut pjsip = pjsip_header();
    let mut dialplan = String::new();
    let mut queues_conf = String::new();

    for tenant in &tenants {
        let slug_str = tenant.slug.as_str();

        let extension_numbers: HashSet<&str> = tenant
            .extensions
            .iter()
            .map(|extension| extension.number.as_str())
            .collect();
        let queue_numbers: HashSet<&str> = tenant
            .queues
            .iter()
            .map(|queue| queue.number.as_str())
            .collect();

        // `[tenant-{slug}]`: un `include` per rotta in ordine di priorità
        // (`list_outbound_routes` è ordinata), poi interni e code. Gli altri
        // context del tenant seguono in `tenant_contexts`.
        let mut tenant_context = format!("[tenant-{slug_str}]\n");
        let mut tenant_contexts = String::new();
        for route in &tenant.outbound_routes {
            if let Some(context) = outbound_route_context(slug_str, route, &tenant.trunks) {
                tenant_context.push_str(&format!(
                    "include => tenant-{slug_str}-out_{}\n",
                    route.priority
                ));
                tenant_contexts.push_str(&context);
            }
        }

        for extension in &tenant.extensions {
            pjsip.push_str(&pjsip_extension(slug_str, extension));
            tenant_context.push_str(&format!(
                "exten => {number},1,Dial(PJSIP/{slug_str}-{number})\n",
                number = extension.number,
            ));
        }

        for trunk in &tenant.trunks {
            let mut identify = false;
            if trunk.auth_mode == TrunkAuthMode::Ip {
                identify = trunk_hosts.get(&host_key(&trunk.host)) == Some(&1);
                if !identify {
                    tracing::warn!(
                        "tenant {slug_str}: l'host {} del trunk {} è usato anche da altri trunk; nessuna identify, le chiamate in entrata da quell'host non sono riconosciute",
                        trunk.host,
                        trunk.name
                    );
                }
            }
            pjsip.push_str(&pjsip_trunk(slug_str, trunk, identify));
            tenant_contexts.push_str(&inbound_trunk_context(
                slug_str,
                trunk,
                &tenant.inbound_routes,
                &extension_numbers,
                &queue_numbers,
            ));
        }

        for queue in &tenant.queues {
            let qualified = format!("{slug_str}-{}", queue.number);
            let mut members = String::new();
            for member in &queue.members {
                members.push_str(&format!("member => PJSIP/{slug_str}-{member}\n"));
            }
            queues_conf.push_str(&format!(
                "[{qualified}]\nstrategy = {strategy}\n{members}\n",
                strategy = queue.strategy.as_asterisk_str(),
            ));
            if extension_numbers.contains(queue.number.as_str()) {
                // La creazione rifiuta già questo caso; qui si coprono dati
                // preesistenti e due creazioni simultanee. Due `exten` per lo
                // stesso numero nello stesso context: Asterisk terrebbe il
                // primo in silenzio. Si scrive solo l'interno e lo si dice.
                tracing::warn!(
                    "tenant {slug_str}: il numero {} è sia un interno sia una coda; nel dialplan resta solo l'interno",
                    queue.number
                );
            } else {
                tenant_context.push_str(&format!(
                    "exten => {number},1,{marker}\nsame => n,Queue({qualified})\n",
                    number = queue.number,
                    marker = queue_marker(&queue.number),
                ));
            }
        }

        dialplan.push_str(&tenant_context);
        dialplan.push('\n');
        dialplan.push_str(&tenant_contexts);
    }

    // Nessun rollback tra i tre file: se una scrittura fallisce, quelli già
    // sostituiti restano nuovi. Ogni singolo file è comunque sempre intero.
    write_atomic(&config_dir.join("pjsip.conf"), &pjsip, Some(0o600))?;
    write_atomic(&config_dir.join("extensions.conf"), &dialplan, None)?;
    write_atomic(&config_dir.join("queues.conf"), &queues_conf, Some(0o600))?;
    Ok(())
}
