use crate::{config::SupervisorConfig, error::SupervisorError};
use std::os::unix::fs::PermissionsExt;

/// Un utente o una password AMI non devono poter spezzare `manager.conf`:
/// niente parentesi quadre (sezioni), `;` (commenti), CR o LF, né vuoti.
/// Le stesse regole valgono alla lettura di `platform_config`.
pub(crate) fn check_ami_credential(value: &str, what: &str) -> Result<(), SupervisorError> {
    if value.is_empty() || value.contains(['[', ']', ';', '\r', '\n']) {
        return Err(SupervisorError::PlatformConfigInvalid(format!(
            "{what}: non può essere vuoto né contenere '[', ']', ';' o a capo"
        )));
    }
    Ok(())
}

pub fn generate_minimal_config(config: &SupervisorConfig) -> Result<(), SupervisorError> {
    // Prima di scrivere qualunque file: credenziali AMI che spezzerebbero
    // `manager.conf` fermano la generazione.
    check_ami_credential(&config.ami_username, "ami_username")?;
    check_ami_credential(&config.ami_password, "ami_password")?;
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
    for dir in ["", "spool", "run", "log"] {
        let path = config.data_dir.join("asterisk-var").join(dir);
        std::fs::create_dir_all(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
    }

    // I dati statici (documentazione XML, definizioni rest-api di ARI) sono
    // nel tarball, accanto ai moduli.
    let astdatadir = config
        .data_dir
        .join("versions")
        .join("asterisk")
        .join(&config.version)
        .join("data")
        .display()
        .to_string();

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

    // AMI solo per AstDB (hot desking): loopback, un utente accettato solo da
    // 127.0.0.1, permesso `system` solo in scrittura (classe delle azioni DB:
    // le loro risposte arrivano anche senza permessi in lettura) e nessun
    // evento (il client fa anche `Login` con `Events: off`). Asterisk 22 non
    // permette di limitare le singole azioni: `system` concede anche
    // `GetConfig`, `Reload`, `ModuleLoad` e `Hangup` (verifica del
    // 2026-11-08), quindi la password AMI vale quanto quella di ARI. Vedi
    // `yggdrasil-ami`.
    std::fs::write(
        config.config_dir.join("manager.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — AMI in loopback per\n\
             ; leggere e scrivere AstDB.\n\
             [general]\n\
             enabled = yes\n\
             webenabled = no\n\
             bindaddr = 127.0.0.1\n\
             port = {}\n\
             displayconnects = no\n\
             \n\
             [{}]\n\
             secret = {}\n\
             deny = 0.0.0.0/0.0.0.0\n\
             permit = 127.0.0.1/255.255.255.255\n\
             write = system\n",
            config.ami_port, config.ami_username, config.ami_password
        ),
    )?;
    std::fs::set_permissions(
        config.config_dir.join("manager.conf"),
        std::fs::Permissions::from_mode(0o600),
    )?;

    if let Some(log_file) = &config.log_file {
        std::fs::write(
            config.config_dir.join("logger.conf"),
            format!(
                "; Generato da yggdrasil-asterisk-supervisor — il log di Asterisk va in\n\
                 ; un file unico, che il supervisore tiene entro due da 10 MiB.\n\
                 [general]\n\
                 \n\
                 [logfiles]\n\
                 {} => notice,warning,error,verbose\n",
                log_file.display()
            ),
        )?;
    }

    Ok(())
}
