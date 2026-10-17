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
//! Per le chiamate (Fase 1) si aggiungono `[global]` con identificazione per
//! IP, il trasporto TCP, i codec `alaw,ulaw`, le sezioni `identify` dei
//! trunk, un context `tenant-{slug}-out-{priorità}` per rotta in uscita e un
//! context `from-trunk-{slug}-{trunk}` per trunk. Le rotte orfane (trunk o
//! destinazione cancellati nel frattempo) sono saltate con un `warn`.
//! I tre file sono sostituiti in modo atomico (temporaneo + rename) e la generazione è serializzata nel processo; non c'è rollback tra i file.

use crate::error::TelephonyError;
use crate::extension::{Extension, list_extensions};
use crate::queue::list_queues;
use crate::route::{
    DestinationKind, InboundRoute, OutboundRoute, list_inbound_routes, list_outbound_routes,
};
use crate::trunk::{Trunk, TrunkAuthMode, list_trunks};
use crate::validation::{
    validate_caller_id, validate_config_value, validate_did, validate_identifier, validate_pattern,
    validate_prepend,
};
use std::collections::HashSet;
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

/// Inizio di `pjsip.conf`: identificazione per indirizzo IP prima che per
/// username (i trunk `ip` non si autenticano) e trasporti UDP e TCP. Nessun
/// endpoint `anonymous`: una richiesta non identificata riceve 401/403 e
/// non entra in nessun context.
fn pjsip_header() -> String {
    "[global]\n\
     type = global\n\
     endpoint_identifier_order = ip,username\n\n\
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

/// Sezioni endpoint, auth e aor di un interno. Il CallerID in uscita
/// dell'interno, se c'è, diventa la variabile di canale `YGG_OUT_CID` letta
/// dai context delle rotte in uscita.
fn pjsip_extension(slug: &str, extension: &Extension) -> String {
    let qualified = format!("{slug}-{}", extension.number);
    let mut set_var = String::new();
    if let Some(caller_id) = &extension.outbound_caller_id {
        if validate_caller_id(caller_id).is_ok() {
            set_var = format!("set_var = YGG_OUT_CID={caller_id}\n");
        } else {
            tracing::warn!(
                "tenant {slug}: CallerID in uscita non valido per l'interno {}; ignorato",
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

/// Sezioni di un trunk. Con `Registration`: registration e auth come in
/// Fase 0, e l'endpoint si autentica anche sulle chiamate in uscita. Con
/// `Ip`: nessuna registration né auth. In entrambi i casi una sezione
/// `identify` riconosce le chiamate in entrata dall'host del provider.
fn pjsip_trunk(slug: &str, trunk: &Trunk) -> String {
    let qualified = format!("{slug}-{}", trunk.name);
    let host = &trunk.host;
    let port = trunk.port;
    let mut out = String::new();
    let mut outbound_auth = String::new();
    if trunk.auth_mode == TrunkAuthMode::Registration {
        out.push_str(&format!(
            "[{qualified}]\n\
             type = registration\n\
             outbound_auth = {qualified}\n\
             server_uri = sip:{host}:{port}\n\
             client_uri = sip:{username}@{host}:{port}\n\n\
             [{qualified}]\n\
             type = auth\n\
             auth_type = userpass\n\
             username = {username}\n\
             password = {password}\n\n",
            username = trunk.username,
            password = trunk.password,
        ));
        outbound_auth = format!("outbound_auth = {qualified}\n");
    }
    out.push_str(&format!(
        "[{qualified}]\n\
         type = aor\n\
         contact = sip:{host}:{port}\n\n\
         [{qualified}]\n\
         type = endpoint\n\
         context = from-trunk-{slug}-{name}\n\
         disallow = all\n\
         allow = alaw,ulaw\n\
         {outbound_auth}\
         aors = {qualified}\n\n\
         [{qualified}]\n\
         type = identify\n\
         endpoint = {qualified}\n\
         match = {host}\n\n",
        name = trunk.name,
    ));
    out
}

/// CallerID di ripiego di una rotta in uscita, se quello dell'interno manca:
/// quello della rotta, poi quello del trunk, altrimenti il numero del
/// chiamante invariato.
fn caller_id_fallback(slug: &str, route: &OutboundRoute, trunk: &Trunk) -> String {
    for candidate in [&route.caller_id, &trunk.caller_id].into_iter().flatten() {
        if validate_caller_id(candidate).is_ok() {
            return candidate.clone();
        }
        tracing::warn!(
            "tenant {slug}: CallerID '{}' non valido (rotta {} o trunk {}); ignorato",
            candidate.escape_debug(),
            route.name,
            trunk.name
        );
    }
    "${CALLERID(num)}".to_string()
}

/// Context `tenant-{slug}-out-{priorità}` di una rotta in uscita, oppure
/// `None` (con un `warn`) se la rotta è orfana o ha valori non validi.
fn outbound_route_context(slug: &str, route: &OutboundRoute, trunks: &[Trunk]) -> Option<String> {
    let Some(trunk) = trunks.iter().find(|trunk| trunk.name == route.trunk) else {
        tracing::warn!(
            "tenant {slug}: la rotta in uscita {} usa il trunk inesistente {}; saltata",
            route.name,
            route.trunk
        );
        return None;
    };
    if validate_pattern(&route.pattern).is_err() || validate_prepend(&route.prepend).is_err() {
        tracing::warn!(
            "tenant {slug}: la rotta in uscita {} ha pattern o prefisso non validi; saltata",
            route.name
        );
        return None;
    }
    let fallback = caller_id_fallback(slug, route, trunk);
    Some(format!(
        "[tenant-{slug}-out-{priority}]\n\
         exten => {pattern},1,Set(CALLERID(num)=${{IF($[\"${{YGG_OUT_CID}}\"!=\"\"]?${{YGG_OUT_CID}}:{fallback})}})\n\
         same => n,Dial(PJSIP/{prepend}${{EXTEN:{strip}}}@{slug}-{trunk})\n\
         same => n,Hangup()\n\n",
        priority = route.priority,
        pattern = route.pattern,
        prepend = route.prepend,
        strip = route.strip,
        trunk = trunk.name,
    ))
}

/// Context `from-trunk-{slug}-{trunk}`: i DID esatti, poi `any`, poi il
/// ramo che registra e rifiuta i DID senza rotta. Le rotte con destinazione
/// inesistente o valori non validi sono saltate con un `warn`.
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
        if validate_did(&route.did).is_err() || validate_identifier(number).is_err() {
            tracing::warn!(
                "tenant {slug}: la rotta in entrata {} ha DID o destinazione non validi; saltata",
                route.name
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
                format!("Queue({slug}-{number})"),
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
        if route.did == "any" {
            any.push_str(&format!("exten => _[+0-9].,1,{target}\n"));
        } else {
            exact.push_str(&format!("exten => {},1,{target}\n", route.did));
        }
    }
    format!(
        "[from-trunk-{slug}-{name}]\n\
         {exact}\
         {any}\
         exten => _[+0-9a-zA-Z].,1,Log(NOTICE,tenant {slug}: DID ${{EXTEN}} senza rotta sul trunk {name})\n\
         same => n,Hangup(1)\n\n",
        name = trunk.name,
    )
}

pub async fn generate_config(
    mongo: &MongoContext,
    config_dir: &Path,
) -> Result<(), TelephonyError> {
    let _guard = GENERATE_LOCK.lock().await;
    let tenants = yggdrasil_db::list_active_tenants(mongo).await?;

    let mut pjsip = pjsip_header();
    let mut dialplan = String::new();
    let mut queues_conf = String::new();

    for tenant in &tenants {
        let slug = TenantSlug::parse(&tenant.slug)?;
        let slug_str = slug.as_str();
        let db = mongo.tenant(&slug);

        let extensions = list_extensions(&db).await?;
        let trunks = list_trunks(&db).await?;
        let queues = list_queues(&db).await?;
        let outbound_routes = list_outbound_routes(&db).await?;
        let inbound_routes = list_inbound_routes(&db).await?;

        let extension_numbers: HashSet<&str> = extensions
            .iter()
            .map(|extension| extension.number.as_str())
            .collect();
        let queue_numbers: HashSet<&str> =
            queues.iter().map(|queue| queue.number.as_str()).collect();

        // `[tenant-{slug}]`: un `include` per rotta in ordine di priorità
        // (`list_outbound_routes` è ordinata), poi interni e code. Gli altri
        // context del tenant seguono in `tenant_contexts`.
        let mut tenant_context = format!("[tenant-{slug_str}]\n");
        let mut tenant_contexts = String::new();
        for route in &outbound_routes {
            if let Some(context) = outbound_route_context(slug_str, route, &trunks) {
                tenant_context.push_str(&format!(
                    "include => tenant-{slug_str}-out-{}\n",
                    route.priority
                ));
                tenant_contexts.push_str(&context);
            }
        }

        for extension in &extensions {
            pjsip.push_str(&pjsip_extension(slug_str, extension));
            tenant_context.push_str(&format!(
                "exten => {number},1,Dial(PJSIP/{slug_str}-{number})\n",
                number = extension.number,
            ));
        }

        for trunk in &trunks {
            pjsip.push_str(&pjsip_trunk(slug_str, trunk));
            tenant_contexts.push_str(&inbound_trunk_context(
                slug_str,
                trunk,
                &inbound_routes,
                &extension_numbers,
                &queue_numbers,
            ));
        }

        for queue in &queues {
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
                    "exten => {number},1,Queue({qualified})\n",
                    number = queue.number,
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
