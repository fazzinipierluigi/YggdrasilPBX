//! Nome del chiamante dalla rubrica nel dialplan (Fase 3, pezzo 6, spec
//! §9.2): la subroutine `tenant-{slug}-cnam` chiede il nome al listener
//! interno del servizio con `CURL()` e un `Gosub` per ramo di destinazione
//! la chiama con la destinazione vera. Solo per i tenant con almeno un
//! contatto condiviso o un interno legato a un utente (pezzo 7, spec §7.7)
//! e `caller_name` diverso da `mai`: gli altri tenant hanno il testo di
//! prima, identico. Con `d=extension:N` il listener cerca prima nei contatti
//! personali dell'utente legato a `N` (pezzo 7, spec §7.2); il dialplan non
//! sa da quale fonte arriva il nome.
//!
//! La forma della subroutine è quella provata dal Task 1
//! (`docs/progress/tasks/2026-12-07-prova-rubrica.md`, vincoli 1-5):
//! - guardia di canale `YGG_CNAM` (senza `_`: non passa ai canali del
//!   `Dial`) prima di `CURLOPT(httpheader)`, che si accumula sul canale;
//! - `conntimeout` e `httptimeout` in secondi (1 s copre tutta la
//!   richiesta), `failurecodes` perché `CURL()` restituisce il corpo anche
//!   con 4xx e 5xx;
//! - chiave solo nell'intestazione `X-Ygg-Key`: `func_curl` scrive l'URL nel
//!   `WARNING` a ogni errore;
//! - numero, nome e destinazione nella query solo con `URIENCODE`;
//! - nessun `ExecIf`: `GotoIf` sul corpo vuoto e un `Set` semplice;
//! - ogni ramo esce da `out` con `Return()`.
//!
//! Indirizzo e chiave del listener arrivano dalle variabili globali
//! `YGG_LOOKUP` e `YGG_LOOKUP_KEY`, scritte via ARI dal servizio
//! (`contacts::lookup` del server): finché mancano la subroutine ritorna
//! subito e la chiamata tiene il nome del provider.

use crate::route::Destination;

/// Nome del context della subroutine del tenant `slug` (già validato).
pub fn cnam_context_name(slug: &str) -> String {
    format!("tenant-{slug}-cnam")
}

/// Subroutine `tenant-{slug}-cnam` (spec §9.2). `ARG1` è la destinazione
/// del ramo, `<tipo>:<numero>`.
pub fn cnam_context(slug: &str) -> String {
    format!(
        "[{context}]\n\
         exten => s,1,GotoIf($[\"${{YGG_CNAM}}\" != \"\"]?out)\n\
         same => n,Set(YGG_CNAM=1)\n\
         same => n,GotoIf($[\"${{YGG_LOOKUP}}\" = \"\"]?out)\n\
         same => n,Set(CURLOPT(conntimeout)=1)\n\
         same => n,Set(CURLOPT(httptimeout)=1)\n\
         same => n,Set(CURLOPT(failurecodes)=400,401,403,404,500,502,503)\n\
         same => n,Set(CURLOPT(httpheader)=X-Ygg-Key: ${{YGG_LOOKUP_KEY}})\n\
         same => n,Set(R=${{CURL(${{YGG_LOOKUP}}/cnam/{slug}?n=${{URIENCODE(${{CALLERID(num)}})}}&c=${{URIENCODE(${{CALLERID(name)}})}}&d=${{URIENCODE(${{ARG1}})}})}})\n\
         same => n,GotoIf($[${{LEN(${{R}})}} = 0]?out)\n\
         same => n,Set(CALLERID(name)=${{R}})\n\
         same => n(out),Return()\n\n",
        context = cnam_context_name(slug),
    )
}

/// Passo che chiama la subroutine prima di `destination` (già validata dal
/// generatore): `Gosub(tenant-{slug}-cnam,s,1(<tipo>:<numero>))`.
pub fn cnam_gosub(slug: &str, destination: &Destination) -> String {
    format!(
        "Gosub({},s,1({}:{}))",
        cnam_context_name(slug),
        destination.kind.as_storage_str(),
        destination.number
    )
}
