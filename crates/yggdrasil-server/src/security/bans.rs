//! Blocchi: creazione con recidiva, revoca e scadenza all'ora giusta.

use super::rebuild_snapshot;
use crate::services::ServiceError;
use crate::tenant::AppState;
use mongodb::bson::{DateTime, oid::ObjectId};
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::security::{
    BAN_HISTORY_DAYS, Ban, BanRule, BanScope, Cidr, Verdict, active_bans, ban_duration,
    canonical_ip, insert_ban, last_ban, lift_ban as lift_ban_in_db, load_settings,
    update_active_ban, verdict,
};

/// Attesa massima fra due controlli della scadenza (rete di sicurezza se
/// qualcuno cambia il DB senza passare da qui).
const MAX_SLEEP: Duration = Duration::from_secs(3600);
/// Ritardo dopo un errore del DB.
const RETRY: Duration = Duration::from_secs(30);

/// Serializza controllo e inserimento di `apply_ban`: due segnalazioni
/// contemporanee sullo stesso IP non creano due blocchi. I blocchi sono rari,
/// un lucchetto unico basta.
static BAN_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Mette un blocco su `ip`. `None` se l'IP è fidato (reti fidate, loopback,
/// host di un trunk risolto): il blocco non si crea. `duration_s` `None`:
/// durata da impostazioni e recidiva, cioè `base · 2^recidive` fino al
/// massimo. La recidiva sale se il blocco precedente dello stesso IP e
/// ambito è finito da meno di `recidive_s`. Ricostruisce l'istantanea e, se
/// l'ambito copre SIP, chiede la rigenerazione dell'ACL.
pub async fn apply_ban(
    state: &AppState,
    ip: IpAddr,
    rule: BanRule,
    scope: BanScope,
    duration_s: Option<u64>,
    by: Option<String>,
    now: DateTime,
) -> Result<Option<Ban>, ServiceError> {
    let ip = canonical_ip(ip);
    let _guard = BAN_LOCK.lock().await;
    let control = state.mongo.control();
    let settings = load_settings(&control)
        .await
        .map_err(ServiceError::internal)?;
    let trunks: Vec<Cidr> = state
        .security
        .trunk_ips()
        .into_iter()
        .map(Cidr::host)
        .collect();
    if verdict(ip, &settings.networks, &trunks, false) == Verdict::Trusted {
        return Ok(None);
    }

    let ip_text = ip.to_string();
    let previous = last_ban(&control, &ip_text, scope)
        .await
        .map_err(ServiceError::internal)?;
    if let Some(previous) = &previous
        && rule != BanRule::Manual
        && previous.end > now
    {
        // Già bloccato: un evento in volo non rinnova il blocco né fa
        // crescere la recidiva.
        return Ok(Some(previous.clone()));
    }
    let recidive_ms = i64::try_from(settings.recidive_s)
        .unwrap_or(i64::MAX)
        .saturating_mul(1000);
    let recidive = match &previous {
        Some(previous)
            if now.timestamp_millis() - previous.end.timestamp_millis() <= recidive_ms =>
        {
            previous.recidive.saturating_add(1)
        }
        _ => 0,
    };
    let seconds = duration_s
        .unwrap_or_else(|| ban_duration(settings.ban_base_s, settings.ban_max_s, recidive));
    let length_ms = i64::try_from(seconds)
        .unwrap_or(i64::MAX)
        .saturating_mul(1000);
    let end = DateTime::from_millis(now.timestamp_millis().saturating_add(length_ms));
    let ban = Ban {
        id: ObjectId::new(),
        ip: ip_text,
        rule,
        scope,
        start: now,
        end,
        purge_at: DateTime::from_millis(
            end.timestamp_millis()
                .saturating_add(BAN_HISTORY_DAYS * DAY_MS),
        ),
        recidive,
        by,
    };
    // Un blocco manuale su un IP già bloccato nello stesso ambito aggiorna
    // quello attivo (fine, regola, autore) invece di crearne un secondo.
    // Lo stesso lucchetto dei blocchi automatici: nessuna corsa fra i due.
    let active = previous
        .as_ref()
        .filter(|previous| rule == BanRule::Manual && previous.end > now);
    if let Some(active) = active {
        let updated = update_active_ban(&control, active.id, now, &ban)
            .await
            .map_err(ServiceError::internal)?;
        if let Some(updated) = updated {
            after_change(state, scope).await?;
            return Ok(Some(updated));
        }
    }
    insert_ban(&control, &ban)
        .await
        .map_err(ServiceError::internal)?;
    after_change(state, scope).await?;
    Ok(Some(ban))
}

/// Toglie il blocco `id` (la fine diventa adesso). `None` se non c'è o è
/// già finito.
pub async fn lift_ban(state: &AppState, id: ObjectId) -> Result<Option<Ban>, ServiceError> {
    let lifted = lift_ban_in_db(&state.mongo.control(), id, DateTime::now())
        .await
        .map_err(ServiceError::internal)?;
    if let Some(ban) = &lifted {
        after_change(state, ban.scope).await?;
    }
    Ok(lifted)
}

async fn after_change(state: &AppState, scope: BanScope) -> Result<(), ServiceError> {
    // Prima le sveglie: anche se la ricostruzione fallisce, l'ACL si
    // rigenera e la scadenza vede il blocco.
    if scope.covers_sip() {
        state.security.acl_refresh.request();
    }
    state.security.ban_wake.notify_one();
    let rebuilt = rebuild_snapshot(state).await;
    if rebuilt.is_err() {
        // Il blocco è nel DB ma non nel firewall HTTP: la scadenza ritenta
        // la ricostruzione finché non riesce.
        state.security.snapshot_dirty.store(true, Ordering::SeqCst);
        state.security.ban_wake.notify_one();
    }
    rebuilt
}

async fn fetch_active(state: &AppState) -> Option<Vec<Ban>> {
    match active_bans(&state.mongo.control(), DateTime::now()).await {
        Ok(bans) => Some(bans),
        Err(error) => {
            tracing::warn!("blocchi attivi non leggibili: {error}");
            None
        }
    }
}

/// Fa scadere i blocchi all'ora giusta: dorme fino alla prossima `end` fra
/// i blocchi attivi, poi ricostruisce l'istantanea e chiede la
/// rigenerazione dell'ACL. Un blocco nuovo lo sveglia.
pub async fn run_ban_expiry(state: AppState, cancel: CancellationToken) {
    let mut active = fetch_active(&state).await.unwrap_or_default();
    loop {
        let now = DateTime::now().timestamp_millis();
        // Istantanea da ricostruire dopo un errore: si riprova subito (il
        // ritardo `RETRY` c'è già stato).
        let wait = if state.security.snapshot_dirty.load(Ordering::SeqCst) {
            Duration::ZERO
        } else {
            match active.iter().map(|ban| ban.end.timestamp_millis()).min() {
                // Un po' dopo la fine, perché la query usa `end > now`.
                Some(end) => Duration::from_millis(u64::try_from(end - now).unwrap_or(0) + 50),
                None => MAX_SLEEP,
            }
            .min(MAX_SLEEP)
        };
        tokio::select! {
            () = cancel.cancelled() => return,
            () = state.security.ban_wake.notified() => {}
            () = tokio::time::sleep(wait) => {}
        }
        let Some(fresh) = fetch_active(&state).await else {
            tokio::select! {
                () = cancel.cancelled() => return,
                () = tokio::time::sleep(RETRY) => {}
            }
            continue;
        };
        let gone: Vec<&Ban> = active
            .iter()
            .filter(|old| !fresh.iter().any(|ban| ban.id == old.id))
            .collect();
        let dirty = state.security.snapshot_dirty.swap(false, Ordering::SeqCst);
        if !gone.is_empty() || dirty {
            if gone.iter().any(|ban| ban.scope.covers_sip()) {
                state.security.acl_refresh.request();
            }
            if let Err(error) = rebuild_snapshot(&state).await {
                // `active` resta com'è: al giro dopo i blocchi scaduti sono
                // ancora «usciti» e la ricostruzione si riprova; lo stesso
                // per un blocco nuovo rimasto fuori dall'istantanea.
                if dirty {
                    state.security.snapshot_dirty.store(true, Ordering::SeqCst);
                }
                tracing::warn!("istantanea del firewall non ricostruita: {error:?}");
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(RETRY) => {}
                }
                continue;
            }
        }
        active = fresh;
    }
}
