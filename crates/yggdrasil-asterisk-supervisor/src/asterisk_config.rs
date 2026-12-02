use crate::{
    config::{SupervisorConfig, security_log_path},
    error::SupervisorError,
};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// File delle classi di musica d'attesa dei tenant, generato dalla telefonia
/// nella cartella di configurazione di Asterisk e incluso da
/// `musiconhold.conf` solo se esiste.
pub const TENANT_MOH_CONF: &str = "musiconhold-tenants.conf";

/// Cartella persistente degli audio dei tenant: `<data_dir>/sounds`, con una
/// sottocartella per tenant (`yggdrasil_telephony::sound::sound_dir` con
/// `data_dir` come base). Sta fuori da `<data_dir>/versions/`, che cambia a
/// ogni aggiornamento di Asterisk.
pub fn sounds_base_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("sounds")
}

/// Radice dello spool delle caselle vocali di `app_voicemail`
/// (`astspooldir` = `<data_dir>/asterisk-var/spool`, più `voicemail`):
/// sotto ci sono `tenant-{slug}/{interno}/INBOX|Old`.
pub fn voicemail_spool_dir(data_dir: &Path) -> PathBuf {
    data_dir
        .join("asterisk-var")
        .join("spool")
        .join("voicemail")
}

/// File delle caselle vocali, generato dalla telefonia
/// (`yggdrasil_telephony::config_gen::VOICEMAIL_CONF`).
pub const VOICEMAIL_CONF: &str = "voicemail.conf";

/// File delle funzioni in chiamata (`yggdrasil_telephony::config_gen::FEATURES_CONF`).
pub const FEATURES_CONF: &str = "features.conf";

/// Testo di [`FEATURES_CONF`], identico a quello di
/// `yggdrasil_telephony::config_gen::render_features_conf` (i due crate non
/// dipendono l'uno dall'altro: un test di `yggdrasil-server` li confronta).
/// `*1` avvia e ferma la registrazione a richiesta (`automixmon`, acceso
/// solo dalle opzioni `X`/`x` di `Dial` e `Queue`); con una registrazione per
/// regola lo stesso `*1` è `ygg_recdeny`, che suona il bip d'errore.
pub const FEATURES_CONF_TEXT: &str = "; Generato da yggdrasil: le modifiche a mano vanno perse.\n\
     [general]\n\
     recordingfailsound = beeperr\n\
     \n\
     [featuremap]\n\
     automixmon => *1\n\
     \n\
     [applicationmap]\n\
     ygg_recdeny => *1,self,Playback,beeperr\n";

/// Crea `path` con `contents` e permessi `mode`, solo se non esiste.
fn write_if_missing(path: &Path, contents: &str, mode: u32) -> Result<(), SupervisorError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
    {
        Ok(mut file) => {
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
            file.write_all(contents.as_bytes())?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub fn generate_minimal_config(config: &SupervisorConfig) -> Result<(), SupervisorError> {
    std::fs::create_dir_all(&config.config_dir)?;
    std::fs::set_permissions(&config.config_dir, std::fs::Permissions::from_mode(0o700))?;

    let astetcdir = config.config_dir.display();
    let astvarlibdir = config.data_dir.join("asterisk-var").display().to_string();

    // Un Asterisk installato dall'updater vive in
    // `<data_dir>/versions/asterisk/<version>/`, con i moduli in `modules/`:
    // la directory dei moduli segue la versione configurata, non un percorso
    // di sistema.
    let astmoddir = config
        .data_dir
        .join("versions")
        .join("asterisk")
        .join(&config.version)
        .join("modules")
        .display()
        .to_string();

    // Asterisk non crea da sé le directory di lavoro dichiarate qui sotto.
    // Ospitano chiavi e database: solo il proprietario, anche se esistevano già.
    // `spool/recording` serve alle registrazioni ARI (`*77`): senza, Asterisk
    // le rifiuta con «No such file or directory». `recordings` raccoglie le
    // registrazioni delle chiamate, `spool/monitor` i tratti del tasto in
    // chiamata (`automixmon` scrive solo lì): Asterisk la creerebbe da sé, ma
    // con `0755`.
    for dir in [
        "",
        "spool",
        "spool/recording",
        "spool/monitor",
        "recordings",
        "run",
        "log",
    ] {
        let path = config.data_dir.join("asterisk-var").join(dir);
        std::fs::create_dir_all(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
    }

    // Gli audio dei tenant: creata qui perché Asterisk e la telefonia la
    // trovino; mai svuotata.
    let sounds = sounds_base_dir(&config.data_dir);
    std::fs::create_dir_all(&sounds)?;
    std::fs::set_permissions(&sounds, std::fs::Permissions::from_mode(0o700))?;

    // I dati statici (documentazione XML, definizioni rest-api di ARI, suoni
    // di sistema in `sounds/`, musica d'attesa in `moh/`) sono nel tarball,
    // accanto ai moduli.
    let datadir = config
        .data_dir
        .join("versions")
        .join("asterisk")
        .join(&config.version)
        .join("data");
    let astdatadir = datadir.display().to_string();

    std::fs::write(
        config.config_dir.join("asterisk.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — configurazione minima Fase 0.\n\
             [directories]\n\
             astetcdir => {astetcdir}\n\
             astmoddir => {astmoddir}\n\
             astvarlibdir => {astvarlibdir}\n\
             astdbdir => {astvarlibdir}\n\
             astkeydir => {astvarlibdir}\n\
             astdatadir => {astdatadir}\n\
             astagidir => {astvarlibdir}/agi-bin\n\
             astspooldir => {astvarlibdir}/spool\n\
             astrundir => {astvarlibdir}/run\n\
             astlogdir => {astvarlibdir}/log\n"
        ),
    )?;

    std::fs::write(
        config.config_dir.join("modules.conf"),
        "; Generato da yggdrasil-asterisk-supervisor — senza questo file Asterisk\n\
         ; non carica alcun modulo.\n\
         [modules]\n\
         autoload = yes\n",
    )?;

    std::fs::write(
        config.config_dir.join("http.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — abilita il server HTTP\n\
             ; usato da ARI.\n\
             [general]\n\
             enabled = yes\n\
             bindaddr = 127.0.0.1\n\
             bindport = {}\n",
            config.ari_port
        ),
    )?;

    std::fs::write(
        config.config_dir.join("ari.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — abilita ARI con un\n\
             ; singolo utente per l'health check del supervisor.\n\
             [general]\n\
             enabled = yes\n\
             channelvars = CHANNEL(linkedid)\n\
             \n\
             [{}]\n\
             type = user\n\
             read_only = no\n\
             password = {}\n",
            config.ari_username, config.ari_password
        ),
    )?;
    std::fs::set_permissions(
        config.config_dir.join("ari.conf"),
        std::fs::Permissions::from_mode(0o600),
    )?;

    // AMI sempre spento: AstDB passa da ARI e dal dialplan (`ygg-astdb`),
    // e i permessi dell'AMI non si restringono alle sole azioni DB. Senza
    // questo file Asterisk 22 lo tiene già spento; scriverlo copre un
    // `manager.conf` rimasto da prove precedenti.
    std::fs::write(
        config.config_dir.join("manager.conf"),
        "; Generato da yggdrasil-asterisk-supervisor — AMI spento.\n\
         [general]\n\
         enabled = no\n",
    )?;

    // Classe `default`: la musica d'attesa di sistema del tarball. Le classi
    // dei tenant (audio della libreria) le scrive la telefonia in
    // TENANT_MOH_CONF; `#tryinclude` non fallisce finché il file non c'è.
    std::fs::write(
        config.config_dir.join("musiconhold.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — musica d'attesa di sistema\n\
             ; e classi dei tenant.\n\
             [default]\n\
             mode = files\n\
             directory = {}\n\
             \n\
             #tryinclude {TENANT_MOH_CONF}\n",
            datadir.join("moh").display()
        ),
    )?;

    // Funzioni in chiamata: il tasto di registrazione `*1`. Testo fisso,
    // letto da Asterisk all'avvio.
    std::fs::write(config.config_dir.join(FEATURES_CONF), FEATURES_CONF_TEXT)?;

    // Caselle vocali: il file lo scrive la telefonia con i PIN (permessi
    // 0640, che `app_voicemail` conserva quando lo riscrive al cambio del PIN
    // dal telefono). Qui solo se manca, perché `app_voicemail` si carichi e
    // il suo reload riesca anche prima della prima generazione.
    write_if_missing(
        &config.config_dir.join(VOICEMAIL_CONF),
        "; Generato da yggdrasil-asterisk-supervisor — nessuna casella finché la\n\
         ; telefonia non genera la configurazione.\n\
         [general]\n\
         format = wav\n\
         pollmailboxes = yes\n\
         pollfreq = 15\n\
         maxlogins = 3\n\
         minpassword = 4\n",
        0o640,
    )?;

    if let Some(log_file) = &config.log_file {
        std::fs::write(
            config.config_dir.join("logger.conf"),
            format!(
                "; Generato da yggdrasil-asterisk-supervisor — il log di Asterisk va in\n\
                 ; un file unico, che il supervisore tiene entro due da 10 MiB; gli eventi\n\
                 ; di sicurezza vanno in security.log, ruotato allo stesso modo, nel\n\
                 ; formato JSON: l'account scelto dal client può contenere virgolette\n\
                 ; e ritorni a capo, che solo il JSON mette sotto escape.\n\
                 [general]\n\
                 \n\
                 [logfiles]\n\
                 {} => notice,warning,error,verbose\n\
                 {} => [json]security\n",
                log_file.display(),
                security_log_path(log_file).display()
            ),
        )?;
    }

    Ok(())
}
