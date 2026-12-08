//! Scheda «Utente collegato» della pagina dell'interno (Fase 3, pezzo 7):
//! lega l'interno a un utente del tenant, che ne vede i contatti personali e
//! ne dà il nome alle chiamate dirette (uno a uno, mai da solo).
//!
//! Con `Extensions: Scrittura` un Select con «Nessuno» e gli utenti
//! collegabili (quelli già collegati a un altro interno non si scelgono, con
//! il loro interno accanto) e un pulsante che salva il legame con
//! un'operazione a sé; con `Lettura` solo l'utente collegato. Una postazione
//! condivisa non si collega: la scheda lo dice e il Select è spento.

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::field::{Field, FieldDescription, FieldLabel};
use crate::components::ui::select_native::SelectNative;
use crate::extensions as texts;
use crate::pages::manage::{
    DetailItem, ErrorAlert, Loading, SectionCard, Toast, general_error, use_hydrated,
};
use crate::server::{
    LinkableUserView, LinkedUserView, extension_link_set, extension_linkable_users,
};
use leptos::prelude::*;

/// «Nome (username)» di un utente.
fn user_label(display_name: &str, username: &str) -> String {
    if display_name.trim().is_empty() {
        username.to_string()
    } else {
        format!("{display_name} ({username})")
    }
}

/// La scheda dell'interno `number`. `hot_desk` dice se è una postazione
/// condivisa (non si collega).
#[component]
pub fn LinkedUserCard(
    user: Option<LinkedUserView>,
    #[prop(into)] hot_desk: Signal<bool>,
    tenant: String,
    number: String,
    can_write: bool,
) -> impl IntoView {
    if !can_write {
        let shown = match user {
            Some(user) => user_label(&user.display_name, &user.username).into_any(),
            None => view! { <span class="text-muted-foreground">{texts::LINKED_USER_NONE}</span> }
                .into_any(),
        };
        return view! {
            <SectionCard title=texts::LINKED_USER class="w-full">
                <dl class="grid gap-3" data-name="LinkedUser">
                    <DetailItem label=texts::LINKED_USER>{shown}</DetailItem>
                </dl>
            </SectionCard>
        }
        .into_any();
    }
    let users = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| extension_linkable_users(tenant.clone()))
    };
    let current = user.map(|user| user.id).unwrap_or_default();
    view! {
        <SectionCard title=texts::LINKED_USER description=texts::LINKED_USER_HINT class="w-full">
            <Suspense fallback=Loading>
                {move || {
                    let (tenant, number, current) = (tenant.clone(), number.clone(), current.clone());
                    Suspend::new(async move {
                        match users.await {
                            Ok(users) => {
                                view! {
                                    <LinkForm
                                        users=users
                                        current=current
                                        hot_desk=hot_desk
                                        tenant=tenant
                                        number=number
                                    />
                                }
                                    .into_any()
                            }
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        }
                    })
                }}
            </Suspense>
        </SectionCard>
    }
    .into_any()
}

/// Select e pulsante del legame.
#[component]
fn LinkForm(
    users: Vec<LinkableUserView>,
    current: String,
    hot_desk: Signal<bool>,
    tenant: String,
    number: String,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let chosen = RwSignal::new(current.clone());
    let toast = RwSignal::new(None::<String>);
    let save = Action::new(move |input: &(String, String, String)| {
        let (tenant, number, user_id) = input.clone();
        async move { extension_link_set(tenant, number, user_id).await }
    });
    Effect::new(move |_| {
        if let Some(Ok(())) = save.value().get() {
            toast.set(Some(
                if chosen.get_untracked().is_empty() {
                    texts::LINK_REMOVED
                } else {
                    texts::LINK_SAVED
                }
                .to_string(),
            ));
        }
    });
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let options = users
        .into_iter()
        .map(|user| {
            let elsewhere = user
                .extension
                .clone()
                .filter(|extension| extension != &number);
            let label = match &elsewhere {
                Some(extension) => format!(
                    "{} — {}",
                    user_label(&user.display_name, &user.username),
                    texts::linked_elsewhere(extension)
                ),
                None => user_label(&user.display_name, &user.username),
            };
            let id = user.id.clone();
            view! {
                <option
                    value=user.id
                    disabled=elsewhere.is_some()
                    selected=move || chosen.get() == id
                >
                    {label}
                </option>
            }
        })
        .collect_view();
    let submit_tenant = tenant.clone();
    let submit_number = number.clone();
    let on_save = move |_| {
        save.dispatch((
            submit_tenant.clone(),
            submit_number.clone(),
            chosen.get_untracked(),
        ));
    };
    let error_tenant = tenant.clone();
    view! {
        <div class="flex flex-col gap-3" data-name="LinkedUserForm">
            {move || toast.get().map(|message| view! { <Toast message=message /> })}
            {move || {
                hot_desk
                    .get()
                    .then(|| {
                        view! {
                            <Alert attr:role="status">
                                <AlertDescription>{texts::LINKED_USER_HOT_DESK_NOTE}</AlertDescription>
                            </Alert>
                        }
                    })
            }}
            {move || {
                general_error(error.get(), &["user_id"])
                    .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
            }}
            <Field class="max-w-xl gap-2">
                <FieldLabel html_for="extension-linked-user">{texts::LINKED_USER}</FieldLabel>
                <SelectNative
                    id="extension-linked-user"
                    value=chosen.read_only()
                    on_change=Callback::new(move |event: leptos::ev::Event| {
                        chosen.set(event_target_value(&event));
                    })
                >
                    <option value="" selected=move || chosen.get().is_empty()>
                        {texts::LINKED_USER_NONE}
                    </option>
                    {options}
                </SelectNative>
                {move || {
                    user_error(error.get())
                        .map(|message| view! { <FieldDescription class="text-destructive">{message}</FieldDescription> })
                }}
            </Field>
            <div>
                <Button
                    variant=ButtonVariant::Default
                    attr:disabled=move || {
                        !hydrated.get() || hot_desk.get() || save.pending().get()
                            || chosen.get() == current
                    }
                    on:click=on_save
                >
                    {texts::LINK_SAVE}
                </Button>
            </div>
        </div>
    }
    .into_any()
}

/// Il messaggio dell'errore del campo `user_id`, se è quello.
fn user_error(error: Option<crate::server::ManageError>) -> Option<String> {
    let error = error?.sanitized();
    (error.field.as_deref() == Some("user_id")).then_some(error.message)
}
