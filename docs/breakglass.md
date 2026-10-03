# Breakglass: accesso di emergenza al RBAC

## Cos'è

Un meccanismo di accesso di emergenza per quando il sistema RBAC ordinario
(ruoli + permessi per modulo) è bloccato o insufficiente per risolvere un
incidente. Un breakglass attivo eleva un utente specifico al livello massimo
(`Scrittura`) su qualunque modulo, per una durata limitata e validata
server-side (massimo 24 ore, mai oltre — `yggdrasil_acl::breakglass::validate_expiry`
rifiuta qualunque `expires_at` più lontano nel futuro, impedendo un bypass
RBAC permanente e invisibile).

Non esiste un campo "modulo" su un grant breakglass: l'elevazione è per
costruzione globale a tutti i moduli, mai limitata a uno specifico — l'unico
scoping possibile è per tenant (`BreakglassScope::Tenant`) o globale a tutti
i tenant (`BreakglassScope::Global`, che richiede un flag di configurazione
esplicito per essere autorizzato).

## Come attivarlo oggi

**Non esiste una rotta HTTP per attivarlo.** `yggdrasil_acl::activate_breakglass`
è una funzione di libreria, oggi chiamata solo dai test automatici — un
platform-admin reale deve inserire a mano un documento nella collezione
`breakglass_grants` del database di controllo (`yggdrasil_control`):

```javascript
db.breakglass_grants.insertOne({
  activated_by: "nome-di-chi-attiva",
  elevated_user: "<user_id esatto dell'utente da elevare>",
  tenant_scope: "acme",   // o null per un'elevazione globale a tutti i tenant
  reason: "descrizione dell'incidente",
  activated_at: new Date(),
  expires_at: new Date(Date.now() + 2 * 60 * 60 * 1000), // max 24 ore da ora
});
```

`elevated_user` deve corrispondere esattamente a `session.subject_id` —
nella pratica, lo `user_id` del documento `User` dell'utente da elevare, non
il suo username.

## Cosa succede quando è attivo

Ad ogni richiesta autenticata, il middleware `authenticate_tenant_user`
(in `yggdrasil-server`) consulta `yggdrasil_acl::is_elevated` e popola
`Extension<yggdrasil_acl::Elevated>` sulla richiesta. L'estrattore `Authorized`
(usato da ogni rotta protetta) lo controlla: se elevato, il livello effettivo
diventa `Scrittura` su qualunque modulo la rotta richieda, indipendentemente
dai ruoli normalmente assegnati all'utente. L'elevazione vale per tutta la
durata del grant (fino a `expires_at`), in qualunque tenant che soddisfi
`tenant_scope` (lo stesso tenant, o qualunque se `tenant_scope` è `null`).

## Come verificare che sia attivo

Stessa query usata internamente da `is_elevated`:

```javascript
db.breakglass_grants.findOne({
  elevated_user: "<user_id>",
  expires_at: { $gt: new Date() },
  $or: [{ tenant_scope: "<slug-tenant>" }, { tenant_scope: null }],
});
```

Se il risultato non è `null`, l'utente è elevato in quel tenant in questo
momento.

## Rischi e mitigazioni

Un inserimento manuale in Mongo (l'unico modo di attivazione reale oggi)
bypassa COMPLETAMENTE `authorize_activation`/`validate_expiry` — quei
controlli vivono solo dentro `activate_breakglass`, mai eseguita da uno
scrittura diretta sulla collezione. Chi ha accesso di scrittura al database
di controllo potrebbe quindi creare un grant globale permanente o quasi,
senza nessuna delle garanzie applicative (durata massima, autorizzazione
esplicita per lo scope globale). La protezione reale oggi è puramente
operativa: nessuna rotta HTTP è esposta, e l'accesso diretto a Mongo
richiede già un livello di fiducia equivalente a root sulla macchina — non
una protezione programmatica.

Nessun grant scaduto viene mai pulito automaticamente: non esiste un TTL
index né un job di pulizia sulla collezione `breakglass_grants`. Un
documento scaduto resta nella collezione per sempre, semplicemente inerte
(la scadenza è verificata a query-time da `is_elevated`, mai a scrittura) —
non un rischio di sicurezza (non elevirà più nessuno), ma una collezione
che cresce senza limite nel tempo.

## Fuori scope

Una rotta HTTP di attivazione (che applicherebbe realmente
`authorize_activation`/`validate_expiry`), una funzione di lettura
dell'audit log di `breakglass_grants` (oggi solo scrittura), e un TTL
index/job di pulizia dei grant scaduti — tutti rimandati, nessuno
implementato da questo documento o dal pezzo di lavoro che lo ha prodotto.
