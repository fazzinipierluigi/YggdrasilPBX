//! Editor dei passi di un attuatore (Fase 5, pezzo 2, spec §18): la scheda
//! «Passi» di `/{t}/admin/actuators/{id}`. L'editor sta in
//! [`crate::pages::flow_steps`], comune agli instradamenti dinamici (pezzo
//! 3, Ruling 12): qui solo il salvataggio dei passi di un attuatore e la
//! modalità [`FlowKind::Actuator`].

use crate::pages::flow_steps::{FlowKind, FlowStepsEditor, SaveFuture};
use crate::server::{ActuatorEditorView, ui_actuator_update};
use leptos::prelude::*;
use yggdrasil_wire::actuators::ActuatorPatchInput;
use yggdrasil_wire::flow::Step;

pub use crate::pages::flow_steps::{AreaRow, ChoiceRow, SwitchRow, TextRow, with_empty};

/// Salva la lista intera dei passi di un attuatore.
fn save_actuator_steps(tenant: String, id: String, steps: Vec<Step>) -> SaveFuture {
    let patch = ActuatorPatchInput {
        steps: Some(steps),
        ..ActuatorPatchInput::default()
    };
    // Un `ActuatorPatchInput` si scrive sempre in JSON.
    let payload = serde_json::to_string(&patch).unwrap_or_default();
    Box::pin(async move { ui_actuator_update(tenant, id, payload).await })
}

/// La scheda «Passi» di un attuatore.
#[component]
pub fn StepsEditor(tenant: String, view: ActuatorEditorView, done_href: String) -> impl IntoView {
    let ActuatorEditorView {
        detail,
        can_write,
        can_use_secrets,
        secrets,
        choices,
    } = view;
    view! {
        <FlowStepsEditor
            tenant=tenant
            id=detail.id
            steps=detail.steps
            problems=detail.problems
            can_write=can_write
            can_use_secrets=can_use_secrets
            secrets=secrets
            choices=choices
            kind=FlowKind::Actuator
            save=save_actuator_steps
            done_href=done_href
        />
    }
    .into_any()
}
