//! Registro delle esecuzioni di un instradamento dinamico (Fase 5, pezzo 3,
//! spec §17): la scheda «Esecuzioni» di `/{t}/admin/dynamic-routes/{id}`.
//! È il registro degli attuatori ([`crate::pages::actuator_runs::RunsTab`])
//! in modalità [`FlowKind::DynamicRoute`]: in più la colonna «Ripiego» con
//! il `Badge` «Sì» e, nell'esecuzione aperta, il ripiego e la destinazione
//! finale. Numeri, URL, corpi e valori delle variabili solo con
//! `PersonalData: Lettura`. Un passo `script` porta la sua voce (nome e
//! revisione con il collegamento, richieste, righe di log ed errore), resa
//! dalla stessa scheda degli attuatori.

use crate::pages::actuator_runs::RunsTab;
use crate::pages::flow_steps::FlowKind;
use leptos::prelude::*;

/// La scheda «Esecuzioni» di un instradamento.
#[component]
pub fn RouteRunsTab(
    tenant: String,
    id: String,
    outcome: String,
    after: String,
    run: Option<String>,
) -> impl IntoView {
    view! {
        <RunsTab
            tenant=tenant
            id=id
            outcome=outcome
            after=after
            run=run
            kind=FlowKind::DynamicRoute
        />
    }
    .into_any()
}
