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
//! I tre file sono sostituiti in modo atomico (temporaneo + rename) e la generazione è serializzata nel processo; non c'è rollback tra i file.

use crate::error::TelephonyError;
use crate::extension::list_extensions;
use crate::queue::list_queues;
use crate::trunk::list_trunks;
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

pub async fn generate_config(
    mongo: &MongoContext,
    config_dir: &Path,
) -> Result<(), TelephonyError> {
    let _guard = GENERATE_LOCK.lock().await;
    let tenants = yggdrasil_db::list_active_tenants(mongo).await?;

    let mut pjsip = String::from(
        "[transport-udp]\n\
         type = transport\n\
         protocol = udp\n\
         bind = 0.0.0.0:5060\n\n",
    );
    let mut dialplan = String::new();
    let mut queues_conf = String::new();

    for tenant in &tenants {
        let slug = TenantSlug::parse(&tenant.slug)?;
        let slug_str = slug.as_str();
        let db = mongo.tenant(&slug);

        dialplan.push_str(&format!("[tenant-{slug_str}]\n"));

        let extensions = list_extensions(&db).await?;
        let extension_numbers: std::collections::HashSet<&str> = extensions
            .iter()
            .map(|extension| extension.number.as_str())
            .collect();

        for extension in &extensions {
            let qualified = format!("{slug_str}-{}", extension.number);
            pjsip.push_str(&format!(
                "[{qualified}]\n\
                 type = endpoint\n\
                 context = tenant-{slug_str}\n\
                 disallow = all\n\
                 allow = ulaw\n\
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
                username = extension.sip_username,
                password = extension.sip_password,
            ));
            dialplan.push_str(&format!(
                "exten => {number},1,Dial(PJSIP/{qualified})\n",
                number = extension.number,
            ));
        }

        for trunk in list_trunks(&db).await? {
            let qualified = format!("{slug_str}-{}", trunk.name);
            pjsip.push_str(&format!(
                "[{qualified}]\n\
                 type = registration\n\
                 outbound_auth = {qualified}\n\
                 server_uri = sip:{host}:{port}\n\
                 client_uri = sip:{username}@{host}:{port}\n\n\
                 [{qualified}]\n\
                 type = auth\n\
                 auth_type = userpass\n\
                 username = {username}\n\
                 password = {password}\n\n\
                 [{qualified}]\n\
                 type = aor\n\
                 contact = sip:{host}:{port}\n\n\
                 [{qualified}]\n\
                 type = endpoint\n\
                 context = tenant-{slug_str}\n\
                 disallow = all\n\
                 allow = ulaw\n\
                 aors = {qualified}\n\n",
                host = trunk.host,
                port = trunk.port,
                username = trunk.username,
                password = trunk.password,
            ));
        }

        for queue in list_queues(&db).await? {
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
                dialplan.push_str(&format!(
                    "exten => {number},1,Queue({qualified})\n",
                    number = queue.number,
                ));
            }
        }

        dialplan.push('\n');
    }

    // Nessun rollback tra i tre file: se una scrittura fallisce, quelli già
    // sostituiti restano nuovi. Ogni singolo file è comunque sempre intero.
    write_atomic(&config_dir.join("pjsip.conf"), &pjsip, Some(0o600))?;
    write_atomic(&config_dir.join("extensions.conf"), &dialplan, None)?;
    write_atomic(&config_dir.join("queues.conf"), &queues_conf, Some(0o600))?;
    Ok(())
}
