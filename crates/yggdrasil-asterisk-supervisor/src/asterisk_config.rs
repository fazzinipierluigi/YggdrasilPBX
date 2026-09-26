use crate::{config::SupervisorConfig, error::SupervisorError};
use std::os::unix::fs::PermissionsExt;

pub fn generate_minimal_config(config: &SupervisorConfig) -> Result<(), SupervisorError> {
    std::fs::create_dir_all(&config.config_dir)?;
    std::fs::set_permissions(&config.config_dir, std::fs::Permissions::from_mode(0o700))?;

    let astetcdir = config.config_dir.display();
    let astvarlibdir = config.data_dir.join("asterisk-var").display().to_string();

    std::fs::write(
        config.config_dir.join("asterisk.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — configurazione minima Fase 0.\n\
             [directories](!)\n\
             astetcdir => {astetcdir}\n\
             astmoddir => /usr/lib/asterisk/modules\n\
             astvarlibdir => {astvarlibdir}\n\
             astdbdir => {astvarlibdir}\n\
             astkeydir => {astvarlibdir}\n\
             astdatadir => {astvarlibdir}\n\
             astagidir => {astvarlibdir}/agi-bin\n\
             astspooldir => {astvarlibdir}/spool\n\
             astrundir => {astvarlibdir}/run\n\
             astlogdir => {astvarlibdir}/log\n"
        ),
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

    std::fs::write(
        config.config_dir.join("pjsip.conf"),
        "; Generato da yggdrasil-asterisk-supervisor — endpoint di test minimo,\n\
         ; sufficiente a dimostrare che Asterisk parte e risponde. La\n\
         ; configurazione da interni/trunk reali arriva con yggdrasil-telephony.\n\
         [transport-udp]\n\
         type = transport\n\
         protocol = udp\n\
         bind = 0.0.0.0\n\
         \n\
         [test-endpoint]\n\
         type = endpoint\n\
         context = default\n\
         disallow = all\n\
         allow = ulaw\n",
    )?;

    Ok(())
}
