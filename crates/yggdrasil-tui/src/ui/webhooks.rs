//! Webhook di un'applicazione nella TUI (Fase 4, pezzo 9): dalla scheda
//! dell'applicazione (tasto `w`) si apre una finestra con l'elenco dei
//! webhook, la schermata del webhook (stato, segreto, registro delle
//! consegne con filtro) e il dettaglio di una consegna con i tentativi e il
//! corpo. Stesse azioni e regole delle pagine web: creazione e modifica con
//! la scelta degli eventi, accensione, «Riattiva» di un sospeso, rotazione
//! del segreto (con «mantieni il precedente»), prova, eliminazione con
//! conferma, «Ritenta».
//!
//! Le regole le applica il servizio (`WebhooksBackend`): qui si offrono solo
//! le azioni che il servizio accetterebbe (`can_act`) e i tipi di evento che
//! l'applicazione può avere (`EventChoice::allowed`). Il segreto `whsec_…`
//! esce solo dalle risposte di creazione e rotazione e si mostra in un
//! riquadro finché chi legge non lo chiude ([`render_secret`]): la finestra
//! dei webhook non lo tiene mai. L'URL intero compare solo nel modulo di
//! modifica; nelle schermate c'è la forma breve, e nessun `Debug` mostra
//! query o credenziali.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::server::{
    CreatedSecretView, DeliveriesPage, DeliveryDetailView, DeliveryRow, EventChoice, ManageError,
    WebhookDetail, WebhookInput, WebhookRow, WebhookUpdateInput, WebhooksView,
};
use yggdrasil_ui::webhooks as texts;

use crate::protocol::Op;
use crate::ui::app::{Action, Effects, FormOverlay, Notice, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{
    KeyHint, centered, error_style, hint_spans, muted_style, ok_style, popup, wrapped,
};
use crate::ui::manage::{clip, fit, form_overlay, heading, item};

/// Lunghezza massima di un URL (come il servizio).
const MAX_URL_CHARS: usize = 2048;
const MAX_DESCRIPTION_CHARS: usize = 200;
/// Stati del filtro del registro, nell'ordine dei tasti (`""`: tutti).
const FILTERS: [&str; 6] = ["", "pending", "delivered", "failed", "dropped", "cancelled"];
const SCOPE_ALL: &str = "all";
const SCOPE_CHOSEN: &str = "chosen";
/// Righe del dettaglio di una consegna scorse con un tasto.
const PAYLOAD_PAGE: u16 = 8;

/// Risposta attesa dalla finestra dei webhook (con [`Purpose::Webhooks`]).
/// Il numero lega la risposta alla schermata che l'ha chiesta: una risposta
/// per una schermata già lasciata si scarta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookCall {
    List(u32),
    Detail(u32),
    /// Pagina del registro; `true`: si aggiunge a quelle già lette.
    Deliveries(u32, bool),
    Delivery(u32),
    /// Azione chiesta da un tasto o da una conferma.
    Done(WebhookDone),
}

/// Azioni della finestra che non passano da un modulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookDone {
    Deleted,
    Pinged,
    Retried,
    Reactivated,
}

/// Invio di un modulo dei webhook: che operazione costruire e che cosa dire
/// dopo. Non porta mai l'URL né il segreto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookSave {
    Create {
        app_id: String,
    },
    /// Con i nomi com'erano (`events`), i tipi del catalogo (`types`) e
    /// l'interruttore com'era: l'interruttore parte solo se cambia (P13) e
    /// una famiglia `call.*` non cambiata resta tale.
    Update {
        app_id: String,
        webhook_id: String,
        events: Vec<String>,
        types: Vec<String>,
        was_enabled: bool,
    },
    Rotate {
        app_id: String,
        webhook_id: String,
    },
}

impl WebhookSave {
    /// Operazione dai valori del modulo.
    pub fn op(&self, form: &Form) -> Result<Op, ManageError> {
        match self {
            Self::Create { app_id } => Ok(Op::WebhookCreate {
                app_id: app_id.clone(),
                input: WebhookInput {
                    url: url_value(form)?,
                    description: description_value(form)?,
                    events: events_value_of(form, &[], &[])?,
                },
            }),
            Self::Update {
                app_id,
                webhook_id,
                events,
                types,
                was_enabled,
            } => {
                let now = form.value("enabled") != "false";
                Ok(Op::WebhookUpdate {
                    app_id: app_id.clone(),
                    webhook_id: webhook_id.clone(),
                    input: WebhookUpdateInput {
                        url: url_value(form)?,
                        description: description_value(form)?,
                        events: events_value_of(form, events, types)?,
                        enabled: (now != *was_enabled).then_some(now),
                    },
                })
            }
            Self::Rotate { app_id, webhook_id } => Ok(Op::WebhookRotateSecret {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                keep_previous: form.value("keep_previous") == "true",
            }),
        }
    }

    /// Avviso dopo l'invio riuscito.
    pub fn done(&self) -> String {
        match self {
            Self::Create { .. } => texts::CREATED.to_string(),
            Self::Update { .. } => texts::SAVED.to_string(),
            Self::Rotate { .. } => texts::SECRET_ROTATED.to_string(),
        }
    }

    /// Il segreto della risposta, solo per creazione e rotazione.
    pub fn secret(&self, reply: &Value) -> Option<CreatedSecretView> {
        match self {
            Self::Create { .. } | Self::Rotate { .. } => decode(reply.clone()).ok(),
            Self::Update { .. } => None,
        }
    }
}

fn url_value(form: &Form) -> Result<String, ManageError> {
    let url = form.value("url").trim().to_string();
    if url.is_empty() || url.chars().count() > MAX_URL_CHARS {
        return Err(ManageError::at("url", texts::INVALID_URL));
    }
    Ok(url)
}

fn description_value(form: &Form) -> Result<String, ManageError> {
    let description = form.value("description").trim().to_string();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(ManageError::at(
            "description",
            yggdrasil_ui::applications::INVALID_DESCRIPTION,
        ));
    }
    Ok(description)
}

/// Tipi del catalogo del modulo di creazione: le opzioni del campo `events`
/// (solo quelli permessi, gli altri non si offrono e non si mandano).
fn catalog_of(form: &Form) -> Vec<String> {
    match form.field("events").map(|field| &field.kind) {
        Some(crate::ui::form::FieldKind::Multi(options)) => {
            options.iter().map(|(name, _)| name.clone()).collect()
        }
        _ => Vec::new(),
    }
}

/// I nomi da mandare (spec §8.3): `*` con «Tutti gli eventi permessi»; con
/// le caselle com'erano, i nomi com'erano; altrimenti i tipi scelti. Almeno
/// un tipo, altrimenti l'errore sul campo.
fn events_value_of(
    form: &Form,
    original: &[String],
    types: &[String],
) -> Result<Vec<String>, ManageError> {
    let all = form.value("scope") != SCOPE_CHOSEN;
    let offered = catalog_of(form);
    let checked: Vec<String> = form
        .chosen("events")
        .into_iter()
        .filter(|name| offered.contains(name))
        .collect();
    if !all && checked.is_empty() {
        return Err(ManageError::at("events", texts::INVALID_EVENTS));
    }
    let types = if types.is_empty() { &offered } else { types };
    Ok(texts::events_to_send(original, types, all, &checked))
}

fn yes_no(value: bool) -> &'static str {
    if value { "sì" } else { "no" }
}

/// Modulo di un webhook: nuovo (`current` assente) o da modificare con i
/// valori attuali. Si offrono solo i tipi che l'applicazione può avere.
pub fn webhook_form(
    app_id: &str,
    choices: &[EventChoice],
    current: Option<&WebhookDetail>,
) -> FormOverlay {
    let allowed: Vec<(String, String)> = choices
        .iter()
        .filter(|choice| choice.allowed)
        .map(|choice| (choice.name.clone(), choice.name.clone()))
        .collect();
    let types: Vec<String> = choices.iter().map(|choice| choice.name.clone()).collect();
    let (all, checked) = match current {
        Some(detail) => texts::checked_events(&detail.events, &types),
        None => (true, Vec::new()),
    };
    let checked: Vec<String> = checked
        .into_iter()
        .filter(|name| allowed.iter().any(|(key, _)| key == name))
        .collect();
    let mut fields = vec![
        Field::text("url", texts::FIELD_URL)
            .with_value(current.map(|detail| detail.url.clone()).unwrap_or_default())
            .max_chars(MAX_URL_CHARS)
            .hint(texts::FIELD_URL_HINT),
        Field::text("description", texts::FIELD_DESCRIPTION)
            .with_value(
                current
                    .and_then(|detail| detail.description.clone())
                    .unwrap_or_default(),
            )
            .max_chars(MAX_DESCRIPTION_CHARS)
            .hint(texts::FIELD_DESCRIPTION_HINT),
        Field::select(
            "scope",
            texts::FIELD_EVENTS,
            vec![
                (SCOPE_ALL.to_string(), texts::ALL_EVENTS.to_string()),
                (SCOPE_CHOSEN.to_string(), "Solo i tipi scelti".to_string()),
            ],
        )
        .with_value(if all { SCOPE_ALL } else { SCOPE_CHOSEN })
        .option_hints(vec![
            (SCOPE_ALL.to_string(), texts::ALL_EVENTS_HINT.to_string()),
            (
                SCOPE_CHOSEN.to_string(),
                "Scegli i tipi nel campo seguente.".to_string(),
            ),
        ]),
        Field::multi("events", "Tipi di evento", allowed)
            .with_chosen(checked)
            .hint(texts::FIELD_EVENTS_HINT),
    ];
    let (title, save) = match current {
        Some(detail) => {
            fields.push(
                Field::select(
                    "enabled",
                    texts::FIELD_ENABLED,
                    vec![
                        ("true".to_string(), "Acceso".to_string()),
                        ("false".to_string(), "Spento".to_string()),
                    ],
                )
                .with_value(detail.enabled.to_string())
                .hint(texts::FIELD_ENABLED_HINT),
            );
            (
                format!("Webhook {}", detail.row.url_display),
                WebhookSave::Update {
                    app_id: app_id.to_string(),
                    webhook_id: detail.row.id.clone(),
                    events: detail.events.clone(),
                    types,
                    was_enabled: detail.enabled,
                },
            )
        }
        None => (
            texts::NEW_WEBHOOK.to_string(),
            WebhookSave::Create {
                app_id: app_id.to_string(),
            },
        ),
    };
    let mut intro = vec![texts::SECTION_DESCRIPTION.to_string()];
    let hidden = choices.iter().filter(|choice| !choice.allowed).count();
    if hidden > 0 {
        intro.push(format!(
            "{hidden} tipi non si offrono: l'applicazione non ha il permesso di vederli."
        ));
    }
    form_overlay(intro, Form::new(&title, fields), Submit::Webhook(save))
}

fn rotate_form(app_id: &str, detail: &WebhookDetail) -> FormOverlay {
    form_overlay(
        vec![texts::ROTATE_DESCRIPTION.to_string()],
        Form::new(
            texts::ROTATE,
            vec![
                Field::select(
                    "keep_previous",
                    texts::KEEP_PREVIOUS,
                    vec![
                        ("false".to_string(), "No".to_string()),
                        ("true".to_string(), "Sì".to_string()),
                    ],
                )
                .with_value("false")
                .hint(texts::KEEP_PREVIOUS_HINT),
            ],
        ),
        Submit::Webhook(WebhookSave::Rotate {
            app_id: app_id.to_string(),
            webhook_id: detail.row.id.clone(),
        }),
    )
}

fn delete_confirm(app_id: &str, row: &WebhookRow) -> Confirm {
    Confirm::new(
        format!("Eliminare il webhook {}?", row.url_display),
        vec![texts::DELETE_DESCRIPTION.to_string()],
        "elimina",
        Then::Reply {
            purpose: Purpose::Webhooks(WebhookCall::Done(WebhookDone::Deleted)),
            op: Box::new(Op::WebhookDelete {
                app_id: app_id.to_string(),
                webhook_id: row.id.clone(),
            }),
        },
    )
}

/// Riquadro del segreto appena creato o ruotato: resta finché chi legge non
/// lo chiude.
pub fn render_secret(frame: &mut Frame, created: &CreatedSecretView) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let lines = vec![
        Line::styled(texts::SECRET_SHOWN_TITLE, bold),
        Line::raw(""),
        Line::styled(texts::SECRET_COPY_NOW, error_style()),
        Line::raw(""),
        Line::from(vec![
            Span::styled(format!("{}: ", texts::COL_URL), muted_style()),
            Span::raw(created.webhook.url_display.clone()),
        ]),
        Line::styled(format!("{}:", texts::SECRET_VALUE_LABEL), muted_style()),
        Line::styled(created.secret.clone(), bold),
        Line::raw(""),
        Line::styled(texts::SECRET_USAGE, muted_style()),
        Line::raw(""),
        Line::from(hint_spans(&[(
            "Invio",
            "chiudi (il segreto non si vedrà più)",
        )])),
    ];
    let area = centered(frame.area(), 100, 16);
    let inner = popup(frame, area, texts::SECRET_SHOWN_TITLE);
    frame.render_widget(wrapped(lines), inner);
}

// --- La finestra ------------------------------------------------------------

/// Una consegna aperta, con il suo dettaglio.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DeliveryOpen {
    id: String,
    detail: Option<DeliveryDetailView>,
    error: Option<String>,
    scroll: u16,
}

/// Un webhook aperto, con le consegne lette.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WebhookOpen {
    id: String,
    detail: Option<WebhookDetail>,
    error: Option<String>,
    deliveries: Vec<DeliveryRow>,
    next_after: Option<String>,
    deliveries_error: Option<String>,
    /// Posizione in [`FILTERS`].
    filter: usize,
    selected: usize,
    delivery: Option<DeliveryOpen>,
}

/// La finestra dei webhook di un'applicazione: elenco, webhook, consegna.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhooksScreen {
    app_id: String,
    app_name: String,
    /// Numero della schermata: cambia a ogni passaggio, e le risposte di una
    /// schermata lasciata si scartano.
    nr: u32,
    list: Option<WebhooksView>,
    error: Option<String>,
    selected: usize,
    webhook: Option<WebhookOpen>,
}

impl WebhooksScreen {
    /// La finestra con le prime richieste: l'elenco.
    pub fn open(app_id: &str, app_name: &str) -> Effects {
        let screen = Self {
            app_id: app_id.to_string(),
            app_name: app_name.to_string(),
            nr: 0,
            list: None,
            error: None,
            selected: 0,
            webhook: None,
        };
        let load = screen.load_list();
        Effects {
            actions: vec![load],
            overlay: Some(Overlay::Webhooks(Box::new(screen))),
            ..Effects::default()
        }
    }

    fn call(call: WebhookCall, op: Op) -> Action {
        Action::Call {
            purpose: Purpose::Webhooks(call),
            op,
        }
    }

    fn load_list(&self) -> Action {
        Self::call(
            WebhookCall::List(self.nr),
            Op::WebhooksList {
                app_id: self.app_id.clone(),
            },
        )
    }

    fn load_detail(&self, id: &str) -> Action {
        Self::call(
            WebhookCall::Detail(self.nr),
            Op::WebhookGet {
                app_id: self.app_id.clone(),
                webhook_id: id.to_string(),
            },
        )
    }

    fn load_deliveries(&self, open: &WebhookOpen, append: bool) -> Action {
        let after = match (&open.next_after, append) {
            (Some(after), true) => after.clone(),
            _ => String::new(),
        };
        Self::call(
            WebhookCall::Deliveries(self.nr, append),
            Op::WebhookDeliveries {
                app_id: self.app_id.clone(),
                webhook_id: open.id.clone(),
                status: FILTERS[open.filter].to_string(),
                after,
            },
        )
    }

    fn load_delivery(&self, webhook_id: &str, delivery_id: &str) -> Action {
        Self::call(
            WebhookCall::Delivery(self.nr),
            Op::WebhookDelivery {
                app_id: self.app_id.clone(),
                webhook_id: webhook_id.to_string(),
                delivery_id: delivery_id.to_string(),
            },
        )
    }

    /// Riletture della schermata aperta.
    pub fn reload(&self) -> Vec<Action> {
        match &self.webhook {
            None => vec![self.load_list()],
            Some(open) => {
                let mut actions = vec![
                    self.load_detail(&open.id),
                    self.load_deliveries(open, false),
                ];
                if let Some(delivery) = &open.delivery {
                    actions.push(self.load_delivery(&open.id, &delivery.id));
                }
                actions
            }
        }
    }

    /// Dopo l'invio riuscito di un modulo: si rilegge quello che è cambiato
    /// (a una creazione si torna all'elenco).
    pub fn after_save(&mut self, save: &WebhookSave) -> Vec<Action> {
        if matches!(save, WebhookSave::Create { .. }) && self.webhook.is_some() {
            self.nr = self.nr.wrapping_add(1);
            self.webhook = None;
        }
        self.reload()
    }

    fn can_act(&self) -> bool {
        match &self.webhook {
            Some(open) => open.detail.as_ref().is_some_and(|detail| detail.can_act),
            None => self.list.as_ref().is_some_and(|view| view.can_act),
        }
    }

    fn selected_row(&self) -> Option<&WebhookRow> {
        self.list.as_ref()?.webhooks.get(self.selected)
    }

    /// Un tasto; `None` chiude la finestra.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Effects> {
        let delivery_open = self
            .webhook
            .as_ref()
            .is_some_and(|open| open.delivery.is_some());
        if delivery_open {
            Some(self.delivery_key(key))
        } else if self.webhook.is_some() {
            Some(self.webhook_key(key))
        } else {
            self.list_key(key)
        }
    }

    fn list_key(&mut self, key: KeyEvent) -> Option<Effects> {
        let len = self.list.as_ref().map_or(0, |view| view.webhooks.len());
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return None,
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                if self.selected + 1 < len {
                    self.selected += 1;
                }
            }
            KeyCode::Char('u') => return Some(Effects::actions(self.reload())),
            KeyCode::Enter => {
                let id = self.selected_row()?.id.clone();
                self.nr = self.nr.wrapping_add(1);
                let open = WebhookOpen {
                    id: id.clone(),
                    detail: None,
                    error: None,
                    deliveries: Vec::new(),
                    next_after: None,
                    deliveries_error: None,
                    filter: 0,
                    selected: 0,
                    delivery: None,
                };
                let actions = vec![self.load_detail(&id), self.load_deliveries(&open, false)];
                self.webhook = Some(open);
                return Some(Effects::actions(actions));
            }
            KeyCode::Char('n') if self.can_act() => {
                let choices = self.list.as_ref().map(|view| view.choices.clone())?;
                return Some(Effects::overlay(Overlay::Form(webhook_form(
                    &self.app_id,
                    &choices,
                    None,
                ))));
            }
            KeyCode::Char('d') if self.can_act() => {
                let row = self.selected_row()?;
                return Some(Effects::overlay(Overlay::Confirm(delete_confirm(
                    &self.app_id,
                    row,
                ))));
            }
            _ => {}
        }
        Some(Effects::default())
    }

    fn webhook_key(&mut self, key: KeyEvent) -> Effects {
        let can_act = self.can_act();
        let app_id = self.app_id.clone();
        let Some(open) = self.webhook.as_mut() else {
            return Effects::default();
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.nr = self.nr.wrapping_add(1);
                self.webhook = None;
                return Effects::actions(vec![self.load_list()]);
            }
            KeyCode::Up => open.selected = open.selected.saturating_sub(1),
            KeyCode::Down => {
                if open.selected + 1 < open.deliveries.len() {
                    open.selected += 1;
                }
            }
            KeyCode::Char('u') => return Effects::actions(self.reload()),
            KeyCode::Char('f') => {
                open.filter = (open.filter + 1) % FILTERS.len();
                open.deliveries.clear();
                open.next_after = None;
                open.selected = 0;
                self.nr = self.nr.wrapping_add(1);
                let open = self.webhook.as_ref();
                return Effects::actions(
                    open.map(|open| vec![self.load_deliveries(open, false)])
                        .unwrap_or_default(),
                );
            }
            KeyCode::Char('m') if open.next_after.is_some() => {
                let open = open.clone();
                return Effects::actions(vec![self.load_deliveries(&open, true)]);
            }
            KeyCode::Enter => {
                let Some(row) = open.deliveries.get(open.selected) else {
                    return Effects::default();
                };
                let delivery_id = row.id.clone();
                let webhook_id = open.id.clone();
                open.delivery = Some(DeliveryOpen {
                    id: delivery_id.clone(),
                    detail: None,
                    error: None,
                    scroll: 0,
                });
                self.nr = self.nr.wrapping_add(1);
                return Effects::actions(vec![self.load_delivery(&webhook_id, &delivery_id)]);
            }
            _ => {}
        }
        let Some(detail) = open.detail.as_ref().filter(|_| can_act) else {
            return Effects::default();
        };
        match key.code {
            KeyCode::Char('e') => {
                let Some(choices) = self.list.as_ref().map(|view| view.choices.clone()) else {
                    return Effects::notice(Notice::error(
                        yggdrasil_ui::server::SERVICE_UNAVAILABLE,
                    ));
                };
                let choices = if detail.choices.is_empty() {
                    choices
                } else {
                    detail.choices.clone()
                };
                Effects::overlay(Overlay::Form(webhook_form(&app_id, &choices, Some(detail))))
            }
            KeyCode::Char('o') => Effects::overlay(Overlay::Form(rotate_form(&app_id, detail))),
            KeyCode::Char('d') => {
                Effects::overlay(Overlay::Confirm(delete_confirm(&app_id, &detail.row)))
            }
            KeyCode::Char('t') => Effects::actions(vec![Self::call(
                WebhookCall::Done(WebhookDone::Pinged),
                Op::WebhookPing {
                    app_id,
                    webhook_id: detail.row.id.clone(),
                },
            )]),
            KeyCode::Char('a') if detail.row.status == "suspended" => {
                // «Riattiva»: il gesto esplicito, con i valori com'erano.
                Effects::actions(vec![Self::call(
                    WebhookCall::Done(WebhookDone::Reactivated),
                    Op::WebhookUpdate {
                        app_id,
                        webhook_id: detail.row.id.clone(),
                        input: WebhookUpdateInput {
                            url: detail.url.clone(),
                            description: detail.description.clone().unwrap_or_default(),
                            events: detail.events.clone(),
                            enabled: Some(true),
                        },
                    },
                )])
            }
            _ => Effects::default(),
        }
    }

    fn delivery_key(&mut self, key: KeyEvent) -> Effects {
        let app_id = self.app_id.clone();
        let Some(open) = self.webhook.as_mut() else {
            return Effects::default();
        };
        let Some(delivery) = open.delivery.as_mut() else {
            return Effects::default();
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                open.delivery = None;
                self.nr = self.nr.wrapping_add(1);
                Effects::default()
            }
            KeyCode::Up => {
                delivery.scroll = delivery.scroll.saturating_sub(1);
                Effects::default()
            }
            KeyCode::Down => {
                delivery.scroll = delivery.scroll.saturating_add(1);
                Effects::default()
            }
            KeyCode::PageUp => {
                delivery.scroll = delivery.scroll.saturating_sub(PAYLOAD_PAGE);
                Effects::default()
            }
            KeyCode::PageDown => {
                delivery.scroll = delivery.scroll.saturating_add(PAYLOAD_PAGE);
                Effects::default()
            }
            KeyCode::Char('u') => {
                let (webhook_id, delivery_id) = (open.id.clone(), delivery.id.clone());
                Effects::actions(vec![self.load_delivery(&webhook_id, &delivery_id)])
            }
            KeyCode::Char('r') if delivery.detail.as_ref().is_some_and(|d| d.can_retry) => {
                Effects::actions(vec![Self::call(
                    WebhookCall::Done(WebhookDone::Retried),
                    Op::WebhookDeliveryRetry {
                        app_id,
                        webhook_id: open.id.clone(),
                        delivery_id: delivery.id.clone(),
                    },
                )])
            }
            _ => Effects::default(),
        }
    }

    /// La risposta di una chiamata della finestra.
    pub fn on_reply(&mut self, call: WebhookCall, result: Result<Value, ManageError>) -> Effects {
        match call {
            WebhookCall::List(nr) => {
                if nr != self.nr {
                    return Effects::default();
                }
                match result.and_then(decode::<WebhooksView>) {
                    Ok(view) => {
                        self.selected = self.selected.min(view.webhooks.len().saturating_sub(1));
                        self.list = Some(view);
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error.message),
                }
            }
            WebhookCall::Detail(nr) => {
                if nr != self.nr {
                    return Effects::default();
                }
                if let Some(open) = self.webhook.as_mut() {
                    match result.and_then(decode::<WebhookDetail>) {
                        Ok(detail) => {
                            open.detail = Some(detail);
                            open.error = None;
                        }
                        Err(error) => open.error = Some(error.message),
                    }
                }
            }
            WebhookCall::Deliveries(nr, append) => {
                if nr != self.nr {
                    return Effects::default();
                }
                if let Some(open) = self.webhook.as_mut() {
                    match result.and_then(decode::<DeliveriesPage>) {
                        Ok(page) => {
                            if append {
                                open.deliveries.extend(page.items);
                            } else {
                                open.deliveries = page.items;
                            }
                            open.next_after = page.next_after;
                            open.deliveries_error = None;
                            open.selected =
                                open.selected.min(open.deliveries.len().saturating_sub(1));
                        }
                        Err(error) => open.deliveries_error = Some(error.message),
                    }
                }
            }
            WebhookCall::Delivery(nr) => {
                if nr != self.nr {
                    return Effects::default();
                }
                if let Some(delivery) = self.webhook.as_mut().and_then(|w| w.delivery.as_mut()) {
                    match result.and_then(decode::<DeliveryDetailView>) {
                        Ok(detail) => {
                            delivery.detail = Some(detail);
                            delivery.error = None;
                        }
                        Err(error) => delivery.error = Some(error.message),
                    }
                }
            }
            WebhookCall::Done(done) => return self.on_done(done, result),
        }
        Effects::default()
    }

    fn on_done(&mut self, done: WebhookDone, result: Result<Value, ManageError>) -> Effects {
        let value = match result {
            Ok(value) => value,
            Err(error) => return Effects::notice(Notice::error(error.message)),
        };
        let (text, leave) = match done {
            WebhookDone::Deleted => (texts::DELETED.to_string(), true),
            WebhookDone::Retried => (texts::RETRY_QUEUED.to_string(), false),
            WebhookDone::Reactivated => (texts::REACTIVATED.to_string(), false),
            WebhookDone::Pinged => {
                let text = match decode::<DeliveryDetailView>(value) {
                    Ok(view) => texts::ping_message(
                        &view.row.status,
                        &texts::attempt_outcome(
                            view.row.last_status_code,
                            view.row.last_error.as_deref(),
                        ),
                    ),
                    Err(error) => return Effects::notice(Notice::error(error.message)),
                };
                (text, false)
            }
        };
        if leave {
            self.nr = self.nr.wrapping_add(1);
            self.webhook = None;
        }
        Effects {
            actions: self.reload(),
            notice: Some(Notice::ok(text)),
            ..Effects::default()
        }
    }

    // --- Disegno ----------------------------------------------------------

    fn keys(&self) -> Vec<KeyHint> {
        let can_act = self.can_act();
        let mut keys = vec![("Esc", "indietro"), ("↑↓", "scegli")];
        match &self.webhook {
            None => {
                if self.selected_row().is_some() {
                    keys.push(("Invio", "apri"));
                }
                if can_act {
                    keys.push(("n", "nuovo"));
                    if self.selected_row().is_some() {
                        keys.push(("d", "elimina"));
                    }
                }
            }
            Some(open) => match &open.delivery {
                None => {
                    if !open.deliveries.is_empty() {
                        keys.push(("Invio", "consegna"));
                    }
                    keys.push(("f", "filtro"));
                    if open.next_after.is_some() {
                        keys.push(("m", "altre"));
                    }
                    if can_act {
                        keys.push(("e", "modifica"));
                        keys.push(("t", "prova"));
                        keys.push(("o", "ruota segreto"));
                        if open
                            .detail
                            .as_ref()
                            .is_some_and(|detail| detail.row.status == "suspended")
                        {
                            keys.push(("a", "riattiva"));
                        }
                        keys.push(("d", "elimina"));
                    }
                }
                Some(delivery) => {
                    keys = vec![("Esc", "indietro"), ("↑↓ PgUp PgDn", "scorri")];
                    if delivery.detail.as_ref().is_some_and(|d| d.can_retry) {
                        keys.push(("r", "ritenta"));
                    }
                }
            },
        }
        keys.push(("u", "aggiorna"));
        keys
    }

    pub fn render(&self, frame: &mut Frame) {
        // Sotto la barra in alto e sopra la riga degli avvisi: l'esito di
        // una prova o di un «Ritenta» si legge con la finestra aperta.
        let screen = frame.area();
        let width = screen.width.min(100);
        let area = Rect {
            x: screen.x + (screen.width - width) / 2,
            y: screen.y + 1,
            width,
            height: screen.height.saturating_sub(4).min(30),
        };
        let title = format!("{} · {}", texts::TITLE, self.app_name);
        let inner = popup(frame, area, &title);
        let [body, keys] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(2)]).areas(inner);
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut selected_line = 0usize;
        let mut scroll = 0usize;
        match &self.webhook {
            None => self.list_lines(&mut lines, &mut selected_line),
            Some(open) => match &open.delivery {
                None => webhook_lines(open, &mut lines, &mut selected_line),
                Some(delivery) => {
                    delivery_lines(delivery, &mut lines);
                    scroll = usize::from(delivery.scroll);
                }
            },
        }
        let height = usize::from(body.height).max(1);
        let skip = if scroll > 0 {
            scroll.min(lines.len().saturating_sub(1))
        } else {
            (selected_line + 2).saturating_sub(height)
        };
        let lines: Vec<Line<'static>> = lines.into_iter().skip(skip).collect();
        frame.render_widget(wrapped(lines), body);
        frame.render_widget(wrapped(Line::from(hint_spans(&self.keys()))), keys);
    }

    fn list_lines(&self, lines: &mut Vec<Line<'static>>, selected_line: &mut usize) {
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let Some(view) = &self.list else {
            if self.error.is_none() {
                lines.push(Line::styled("Lettura in corso…", muted_style()));
            }
            return;
        };
        if view.webhooks.is_empty() {
            lines.push(heading(texts::NO_WEBHOOKS));
            lines.push(Line::styled(texts::NO_WEBHOOKS_HINT, muted_style()));
            lines.push(Line::styled(texts::SECTION_DESCRIPTION, muted_style()));
            return;
        }
        lines.push(Line::styled(
            format!(
                "  {} {} {} {}",
                fit(texts::COL_URL, 28),
                fit(texts::COL_STATUS, 9),
                fit(texts::COL_EVENTS, 10),
                texts::COL_LAST_DELIVERY
            ),
            muted_style(),
        ));
        for (index, row) in view.webhooks.iter().enumerate() {
            if index == self.selected {
                *selected_line = lines.len();
            }
            lines.push(webhook_line(row, index == self.selected));
        }
    }
}

/// Una riga dell'elenco dei webhook: indirizzo breve, stato, eventi e
/// l'ultima consegna.
pub fn webhook_line(row: &WebhookRow, selected: bool) -> Line<'static> {
    let last = match (row.last_delivery_at, row.last_delivery_ok) {
        (Some(at), Some(true)) => format!("✓ {}", format_restart(at)),
        (Some(at), _) => format!("✗ {}", format_restart(at)),
        (None, _) => texts::NEVER.to_string(),
    };
    let line = Line::raw(format!(
        "{} {} {} {} {}",
        if selected { "›" } else { " " },
        fit(&row.url_display, 28),
        fit(texts::status_label(&row.status), 9),
        fit(&texts::events_summary(row.events_count), 10),
        last
    ));
    if selected {
        line.style(Style::new().add_modifier(Modifier::REVERSED))
    } else if row.status == "active" {
        line
    } else {
        line.style(muted_style())
    }
}

fn events_line(detail: &WebhookDetail) -> String {
    if detail.events.iter().any(|name| name == "*") {
        return texts::ALL_EVENTS.to_string();
    }
    format!(
        "{} ({})",
        texts::events_summary(detail.row.events_count),
        clip(&detail.events.join(", "), 50)
    )
}

fn webhook_lines(open: &WebhookOpen, lines: &mut Vec<Line<'static>>, selected_line: &mut usize) {
    if let Some(error) = &open.error {
        lines.push(Line::styled(error.clone(), error_style()));
    }
    let Some(detail) = &open.detail else {
        if open.error.is_none() {
            lines.push(Line::styled("Lettura in corso…", muted_style()));
        }
        return;
    };
    lines.push(heading(&detail.row.url_display));
    lines.push(item(
        texts::FIELD_DESCRIPTION,
        detail
            .description
            .clone()
            .unwrap_or_else(|| texts::NO_DESCRIPTION.to_string()),
    ));
    lines.push(item(
        texts::COL_STATUS,
        format!(
            "{} · {}: {}",
            texts::status_label(&detail.row.status),
            texts::FIELD_ENABLED,
            yes_no(detail.enabled)
        ),
    ));
    lines.push(item(texts::COL_EVENTS, events_line(detail)));
    if let Some(expires) = detail.previous_secret_expires_at {
        lines.push(item(
            "Segreto precedente valido fino al",
            format_restart(expires),
        ));
    }
    lines.push(Line::styled(texts::SECRET_VALUE_HIDDEN, muted_style()));
    if detail.row.status == "suspended" {
        lines.push(Line::styled(texts::SUSPENDED_TITLE, error_style()));
        lines.push(Line::styled(texts::SUSPENDED_DESCRIPTION, muted_style()));
    }
    lines.push(Line::raw(""));
    lines.push(heading(&format!(
        "{} · {}: {}",
        texts::DELIVERIES_TITLE,
        texts::FILTER_STATUS,
        filter_label(open.filter)
    )));
    if let Some(error) = &open.deliveries_error {
        lines.push(Line::styled(error.clone(), error_style()));
    }
    if open.deliveries.is_empty() {
        if open.deliveries_error.is_none() {
            lines.push(Line::styled(texts::NO_DELIVERIES, muted_style()));
            lines.push(Line::styled(texts::NO_DELIVERIES_HINT, muted_style()));
        }
        return;
    }
    lines.push(Line::styled(
        format!(
            "  {} {} {} {} {}",
            fit(texts::COL_DATE, 26),
            fit(texts::COL_EVENT, 20),
            fit(texts::COL_STATUS, 10),
            fit("Tn", 2),
            texts::COL_OUTCOME
        ),
        muted_style(),
    ));
    for (index, row) in open.deliveries.iter().enumerate() {
        if index == open.selected {
            *selected_line = lines.len();
        }
        lines.push(delivery_line(row, index == open.selected));
    }
    if open.next_after.is_some() {
        lines.push(Line::styled(
            format!("  {} (m)", texts::LOAD_MORE),
            muted_style(),
        ));
    }
}

fn filter_label(index: usize) -> String {
    match FILTERS.get(index).copied().unwrap_or_default() {
        "" => texts::FILTER_ALL.to_string(),
        status => texts::delivery_status_label(status).to_string(),
    }
}

/// Esito di un tentativo in una riga stretta: «HTTP 500» o il testo
/// del motivo.
fn short_outcome(status_code: Option<u16>, error: Option<&str>) -> String {
    match (status_code, error) {
        (Some(code), Some("http_status")) => format!("HTTP {code}"),
        _ => texts::attempt_outcome(status_code, error),
    }
}

fn delivery_line(row: &DeliveryRow, selected: bool) -> Line<'static> {
    let line = Line::raw(format!(
        "{} {} {} {} {} {}",
        if selected { "›" } else { " " },
        fit(&format_restart(row.created_at), 26),
        fit(&row.event_type, 20),
        fit(texts::delivery_status_label(&row.status), 10),
        fit(&row.attempts_count.to_string(), 2),
        clip(
            &short_outcome(row.last_status_code, row.last_error.as_deref()),
            14
        )
    ));
    if selected {
        line.style(Style::new().add_modifier(Modifier::REVERSED))
    } else {
        line
    }
}

fn delivery_lines(open: &DeliveryOpen, lines: &mut Vec<Line<'static>>) {
    if let Some(error) = &open.error {
        lines.push(Line::styled(error.clone(), error_style()));
    }
    let Some(view) = &open.detail else {
        if open.error.is_none() {
            lines.push(Line::styled("Lettura in corso…", muted_style()));
        }
        return;
    };
    let row = &view.row;
    lines.push(heading(&format!(
        "{} · {}",
        texts::DELIVERY_TITLE,
        row.event_type
    )));
    lines.push(item(
        texts::COL_STATUS,
        texts::delivery_status_label(&row.status),
    ));
    lines.push(item(texts::COL_AT, format_restart(row.created_at)));
    if let Some(next) = row.next_attempt_at {
        lines.push(item("Prossimo tentativo", format_restart(next)));
    }
    if let Some(error) = &view.error {
        lines.push(item("Chiusa", texts::closure_label(error)));
    }
    lines.push(Line::raw(""));
    lines.push(heading(texts::ATTEMPTS_TITLE));
    if view.attempts.is_empty() {
        lines.push(Line::styled(texts::NO_ATTEMPTS, muted_style()));
    }
    for attempt in &view.attempts {
        let outcome = texts::attempt_outcome(attempt.status_code, attempt.error.as_deref());
        let style = if attempt.error.is_some() {
            error_style()
        } else {
            ok_style()
        };
        lines.push(Line::from(vec![
            Span::raw(format!(
                "  {} {} ",
                fit(&format_restart(attempt.at), 26),
                fit(&format!("{} ms", attempt.duration_ms), 9)
            )),
            Span::styled(outcome, style),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(heading(texts::PAYLOAD_TITLE));
    match (&view.payload, view.payload_hidden) {
        (Some(payload), _) => {
            lines.extend(payload.lines().map(|line| Line::raw(line.to_string())));
        }
        (None, true) => lines.push(Line::styled(texts::PAYLOAD_HIDDEN, muted_style())),
        (None, false) => lines.push(Line::styled("—", muted_style())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::form::FieldKind;

    fn choices() -> Vec<EventChoice> {
        vec![
            EventChoice {
                name: "call.ended".into(),
                allowed: true,
                reason: None,
            },
            EventChoice {
                name: "call.started".into(),
                allowed: true,
                reason: None,
            },
            EventChoice {
                name: "cdr.created".into(),
                allowed: false,
                reason: Some("serve Cdr".into()),
            },
        ]
    }

    fn row() -> WebhookRow {
        WebhookRow {
            id: "w1".into(),
            url_display: "https://crm.example.com/hook".into(),
            events_count: 2,
            groups: vec!["call".into()],
            status: "active".into(),
            last_delivery_at: None,
            last_delivery_ok: None,
        }
    }

    fn detail(events: &[&str], enabled: bool) -> WebhookDetail {
        WebhookDetail {
            row: row(),
            application_name: "crm".into(),
            url: "https://crm.example.com/hook?k=segreto".into(),
            description: None,
            events: events.iter().map(|name| name.to_string()).collect(),
            enabled,
            suspended_at: None,
            previous_secret_expires_at: None,
            choices: choices(),
            can_act: true,
        }
    }

    fn set(form: &mut Form, name: &str, value: &str) {
        if let Some(field) = form.field_mut(name) {
            field.value = value.to_string();
        }
    }

    #[test]
    fn only_allowed_types_are_offered_and_sent() {
        let overlay = webhook_form("app-1", &choices(), None);
        let field = overlay.form.field("events").unwrap();
        let FieldKind::Multi(options) = &field.kind else {
            panic!("campo a scelta multipla atteso");
        };
        let offered: Vec<&str> = options.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(offered, ["call.ended", "call.started"]);
        let Submit::Webhook(save) = &overlay.submit else {
            panic!("invio di un webhook atteso");
        };
        let mut form = overlay.form.clone();
        set(&mut form, "url", " https://crm.example.com/h ");
        // «Tutti gli eventi permessi»: `*`.
        let Ok(Op::WebhookCreate { input, .. }) = save.op(&form) else {
            panic!("creazione attesa");
        };
        assert_eq!(input.url, "https://crm.example.com/h");
        assert_eq!(input.events, ["*"]);
        // Solo i tipi scelti: almeno uno.
        set(&mut form, "scope", SCOPE_CHOSEN);
        assert_eq!(
            save.op(&form).unwrap_err(),
            ManageError::at("events", texts::INVALID_EVENTS)
        );
        if let Some(field) = form.field_mut("events") {
            field.chosen = vec!["call.ended".into(), "cdr.created".into()];
        }
        let Ok(Op::WebhookCreate { input, .. }) = save.op(&form) else {
            panic!("creazione attesa");
        };
        assert_eq!(
            input.events,
            ["call.ended"],
            "il tipo non offerto non parte"
        );
        // L'indirizzo è obbligatorio.
        set(&mut form, "url", "  ");
        assert_eq!(
            save.op(&form).unwrap_err(),
            ManageError::at("url", texts::INVALID_URL)
        );
    }

    /// P13: l'interruttore parte solo se cambia; una famiglia non toccata
    /// resta tale.
    #[test]
    fn enabled_only_when_changed_and_families_kept() {
        let overlay = webhook_form("app-1", &choices(), Some(&detail(&["call.*"], true)));
        let Submit::Webhook(save) = &overlay.submit else {
            panic!("invio di un webhook atteso");
        };
        let mut form = overlay.form.clone();
        // Il modulo mostra l'URL com'è salvato, per poterlo modificare.
        assert_eq!(form.value("url"), "https://crm.example.com/hook?k=segreto");
        assert_eq!(form.value("scope"), SCOPE_CHOSEN);
        assert_eq!(form.chosen("events"), ["call.ended", "call.started"]);
        let Ok(Op::WebhookUpdate { input, .. }) = save.op(&form) else {
            panic!("modifica attesa");
        };
        assert_eq!(input.enabled, None);
        assert_eq!(input.events, ["call.*"]);
        set(&mut form, "enabled", "false");
        let Ok(Op::WebhookUpdate { input, .. }) = save.op(&form) else {
            panic!("modifica attesa");
        };
        assert_eq!(input.enabled, Some(false));
        // Un webhook spento che resta spento: nessun `enabled`.
        let overlay = webhook_form("app-1", &choices(), Some(&detail(&["*"], false)));
        let Submit::Webhook(save) = &overlay.submit else {
            panic!("invio di un webhook atteso");
        };
        let Ok(Op::WebhookUpdate { input, .. }) = save.op(&overlay.form) else {
            panic!("modifica attesa");
        };
        assert_eq!(input.enabled, None);
        assert_eq!(input.events, ["*"]);
    }

    #[test]
    fn no_debug_shows_url_query() {
        let overlay = webhook_form("app-1", &choices(), Some(&detail(&["*"], true)));
        let debug = format!("{overlay:?}");
        assert!(!debug.contains("segreto"), "{debug}");
        let screen = format!("{:?}", detail(&["*"], true));
        assert!(!screen.contains("segreto"), "{screen}");
    }

    #[test]
    fn rotate_keeps_previous_only_when_asked() {
        let overlay = rotate_form("app-1", &detail(&["*"], true));
        let Submit::Webhook(save) = &overlay.submit else {
            panic!("invio di un webhook atteso");
        };
        let mut form = overlay.form.clone();
        let Ok(Op::WebhookRotateSecret { keep_previous, .. }) = save.op(&form) else {
            panic!("rotazione attesa");
        };
        assert!(!keep_previous);
        set(&mut form, "keep_previous", "true");
        let Ok(Op::WebhookRotateSecret { keep_previous, .. }) = save.op(&form) else {
            panic!("rotazione attesa");
        };
        assert!(keep_previous);
    }

    #[test]
    fn secret_only_from_create_and_rotate_replies() {
        let reply = serde_json::to_value(CreatedSecretView {
            webhook: row(),
            secret: "whsec_SEGRETO".into(),
        })
        .unwrap();
        let create = WebhookSave::Create { app_id: "a".into() };
        let rotate = WebhookSave::Rotate {
            app_id: "a".into(),
            webhook_id: "w1".into(),
        };
        let update = WebhookSave::Update {
            app_id: "a".into(),
            webhook_id: "w1".into(),
            events: Vec::new(),
            types: Vec::new(),
            was_enabled: true,
        };
        assert!(create.secret(&reply).is_some());
        assert!(rotate.secret(&reply).is_some());
        assert!(update.secret(&reply).is_none());
        let shown = format!("{:?}", Overlay::Secret(create.secret(&reply).unwrap()));
        assert!(!shown.contains("SEGRETO"), "{shown}");
    }
}
