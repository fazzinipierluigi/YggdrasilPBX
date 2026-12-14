//! Sezione Interni del tenant: elenco con stato di registrazione e
//! chiamate in corso, dettaglio, creazione e modifica, rigenerazione della
//! password SIP ed eliminazione, come le pagine `/{t}/admin/extensions`.
//! Le credenziali SIP si vedono una sola volta, in una finestra che le
//! dimentica alla chiusura.
//!
//! Il modulo di modifica è quello completo della pagina web (dati, classe
//! di servizio, telefoni, cellulare e postazione condivisa) e si salva con
//! `extension_save`. Dal dettaglio, con `Scrittura`: PIN di accesso alle
//! postazioni (mai mostrato, il campo si svuota) oppure, per una
//! postazione, chi far entrare e "libera". Le regole le applica il
//! servizio: la TUI manda solo i valori del modulo. In fondo al dettaglio
//! il follow-me (`ui/follow_me.rs`), poi la presenza (`ui/presence.rs`,
//! con i suoi permessi) e il filtro segretaria.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::extensions::{
    LINKED_USER, LINKED_USER_HINT, LINKED_USER_HOT_DESK_NOTE, LINKED_USER_NONE,
};
use yggdrasil_ui::pages::extensions::{
    ALLOWED_NETWORKS_HINT, CALLER_ID_HINT, CAN_RECORD_DESCRIPTION, CAN_RECORD_LABEL, CLASS_HINT,
    DELETE_DESCRIPTION, DEVICES_HINT, HOT_DESK_DESCRIPTION, MOBILE_HINT, NAME_HINT,
    NOBODY_MAY_ENTER, NUMBER_HINT, PIN_HINT, PIN_INTRO, REGENERATE_DESCRIPTION, WEBRTC_DESCRIPTION,
    WEBRTC_LABEL, delete_warning, desk_device_value, desk_login_options, mobile_mode_label,
    mobile_warning, registered_label, visible_extensions, web_allowed,
};
use yggdrasil_ui::pages::manage::{REGISTRATION_UNAVAILABLE, Sort};
use yggdrasil_ui::security::{
    ENCRYPTION_CHOICES, ENCRYPTION_LABEL, MANDATORY_LIMIT_NOTE, TLS_OFF_NOTE, encryption_label,
    parse_networks_lines,
};
use yggdrasil_ui::server::{
    AccessLevel, CallsAvailability, ExtensionChoices, ExtensionDetail, ExtensionDevices,
    ExtensionInput, ExtensionList, ExtensionRow, ExtensionSettingsInput, ExtensionUsage,
    INVALID_WEBRTC, LinkableUserView, LinkedUserView, MOBILE_TOGETHER, ManageError, NOT_FOUND,
    Permissions, Pin, PresenceView, SipCredentials,
};

use crate::protocol::{Op, RecordTarget};
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::follow_me;
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, centered, error_style, hint_spans, muted_style, popup, wrapped};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, PERIOD, Save, delete_confirm, fit, form_overlay, heading,
    item, permissions, registration_spans,
};
use crate::ui::presence;
use crate::ui::recordings;
use crate::ui::secretary_filter;
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Extensions;

/// Chiamate in corso nell'elenco, come la colonna della web.
fn calls_cell(calls: CallsAvailability, count: Option<u32>) -> String {
    match (calls, count) {
        (CallsAvailability::Known, Some(count)) if count > 0 => count.to_string(),
        (CallsAvailability::Known, _) => "—".to_string(),
        _ => "n/d".to_string(),
    }
}

impl Kind for Extensions {
    type List = ExtensionList;
    type Row = ExtensionRow;
    type Detail = ExtensionDetail;
    type Extra = ();

    const SECTION: Section = Section::Extensions;
    const LIST_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const DETAIL_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const EDIT_LAST_OPTIONAL: bool = true;
    const NOUN: (&'static str, &'static str) = ("interno", "interni");
    const EMPTY_TITLE: &'static str = "Nessun interno";
    const EMPTY_WRITE: &'static str =
        "Crea il primo interno (tasto n): riceverai le credenziali SIP da inserire nel telefono.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora interni. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.extensions
    }

    fn list_op() -> Op {
        Op::ExtensionsList
    }

    fn detail_op(key: &str) -> Op {
        Op::ExtensionGet {
            number: key.to_string(),
        }
    }

    fn rows(list: &ExtensionList) -> &[ExtensionRow] {
        &list.rows
    }

    fn visible(list: &ExtensionList, query: &str) -> Vec<ExtensionRow> {
        visible_extensions(&list.rows, query, Sort::from_query(None))
    }

    fn key(row: &ExtensionRow) -> &str {
        &row.number
    }

    fn summary(list: &ExtensionList) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if list.registration_available {
            let registered = list
                .rows
                .iter()
                .filter(|row| {
                    row.registration == yggdrasil_ui::server::RegistrationState::Registered
                })
                .count();
            lines.push(Line::styled(
                registered_label(registered, list.rows.len()),
                muted_style(),
            ));
        } else {
            lines.push(Line::styled(REGISTRATION_UNAVAILABLE, muted_style()));
        }
        if list.calls == CallsAvailability::Unavailable {
            lines.push(Line::styled(
                "Chiamate in corso non disponibili: Asterisk non risponde.",
                muted_style(),
            ));
        }
        lines
    }

    fn list_more_op(permissions: &Permissions) -> Option<Op> {
        presence::list_op(permissions)
    }

    fn header_more(list: &ExtensionList, more: Option<&Value>) -> String {
        let mut header = Self::header(list);
        header.extend(presence::header(more));
        header
    }

    fn row_line_more(
        row: &ExtensionRow,
        list: &ExtensionList,
        more: Option<&Value>,
    ) -> Line<'static> {
        let mut line = Self::row_line(row, list);
        if let Some(cell) = presence::cell(&row.number, more) {
            line.spans.push(Span::raw(cell));
        }
        line
    }

    fn header(list: &ExtensionList) -> String {
        let mut header = format!(
            "{} {} {} {}",
            fit("Numero", 8),
            fit("Nome", 14),
            fit("CallerID", 13),
            fit("Registrazione", 16)
        );
        if list.calls != CallsAvailability::Hidden {
            header.push_str(" Chiam.");
        }
        header
    }

    fn row_line(row: &ExtensionRow, list: &ExtensionList) -> Line<'static> {
        let mut spans = vec![Span::raw(format!(
            "{} {} {} ",
            fit(&row.number, 8),
            fit(&row.display_name, 14),
            fit(row.outbound_caller_id.as_deref().unwrap_or("—"), 13),
        ))];
        spans.extend(registration_spans(row.registration, 16));
        if list.calls != CallsAvailability::Hidden {
            spans.push(Span::raw(format!(
                " {}",
                calls_cell(list.calls, row.active_calls)
            )));
        }
        Line::from(spans)
    }

    fn detail_title(key: &str) -> String {
        format!("Interno {key}")
    }

    fn detail_lines(detail: &ExtensionDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![heading("Stato")];
        let mut registration = vec![Span::styled("Registrazione del telefono: ", muted_style())];
        registration.extend(registration_spans(detail.registration, 0));
        lines.push(Line::from(registration));
        match (detail.calls, detail.active_calls) {
            (CallsAvailability::Known, Some(count)) => {
                lines.push(item("Chiamate in corso", count.to_string()));
            }
            (CallsAvailability::Unavailable, _) => lines.push(item(
                "Chiamate in corso",
                "non disponibili (Asterisk non risponde)",
            )),
            _ => {}
        }
        lines.push(Line::raw(""));
        lines.push(heading("Dati dell'interno"));
        lines.push(item("Numero", detail.number.clone()));
        lines.push(item("Nome", detail.display_name.clone()));
        lines.push(item(
            "CallerID in uscita",
            detail
                .outbound_caller_id
                .clone()
                .unwrap_or_else(|| "—".to_string()),
        ));
        lines.push(item(ENCRYPTION_LABEL, encryption_label(&detail.encryption)));
        lines.push(item(LINKED_USER, linked_user_label(detail.user.as_ref())));
        lines.push(Line::raw(""));
        lines.extend(devices_lines(&detail.devices));
        lines.push(Line::raw(""));
        lines.push(heading("Credenziali SIP"));
        lines.push(item("Nome utente", detail.sip_username.clone()));
        lines.push(item(
            "Server (dominio SIP)",
            server_label(&detail.sip_server),
        ));
        lines.push(item("Porta", format!("{} (UDP o TCP)", detail.sip_port)));
        lines.push(item("Password", "Non visualizzabile"));
        lines.push(Line::styled(
            "La password non viene mai mostrata dopo la creazione. Se l'hai persa o vuoi cambiarla, rigenerala.",
            muted_style(),
        ));
        lines
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Op::ExtensionBlockers {
            number: key.to_string(),
        })
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let usage: ExtensionUsage = blockers
            .and_then(|value| decode(value).ok())
            .unwrap_or_default();
        delete_confirm(DeleteInfo {
            question: format!("Eliminare l'interno {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "l'interno",
            warning: delete_warning(&usage),
            inbound: usage.routes,
            outbound: Vec::new(),
            hidden: usage.hidden_routes,
            blocked_description: None,
            op: Op::ExtensionDelete {
                number: key.to_string(),
            },
            done: format!("Interno {key} eliminato"),
        })
    }

    /// Le scelte dicono se il SIP cifrato è acceso (campo «Cifratura»).
    fn new_fetch() -> Option<Op> {
        Some(Op::ExtensionFormOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let choices: ExtensionChoices = fetched.map(decode).transpose()?.unwrap_or_default();
        let mut intro = vec![
            "Dopo la creazione vedrai le credenziali SIP per configurare il telefono: la password verrà mostrata una sola volta.".to_string(),
        ];
        if !choices.tls_available {
            intro.push(TLS_OFF_NOTE.to_string());
        }
        Ok(form_overlay(
            intro,
            Form::new(
                "Nuovo interno",
                vec![
                    Field::text("number", "Numero")
                        .max_chars(64)
                        .hint(NUMBER_HINT),
                    Field::text("display_name", "Nome").hint(NAME_HINT),
                    Field::text("outbound_caller_id", "CallerID in uscita")
                        .max_chars(20)
                        .hint(CALLER_ID_HINT),
                    encryption_field("nessuna"),
                ],
            ),
            Submit::Extension(Save::Create),
        ))
    }

    /// Il dettaglio (dispositivi attuali) e le classi da proporre.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![
            Self::detail_op(key),
            Op::ExtensionFormOptions,
            recordings::options_op(RecordTarget::Extension, key),
            Op::ExtensionLinkableUsers,
        ]
    }

    fn edit_form(row: &ExtensionRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let mut fetched = fetched.into_iter();
        let detail: Option<ExtensionDetail> = fetched.next().map(decode).transpose()?.flatten();
        let Some(detail) = detail else {
            return Err(ManageError::general(NOT_FOUND));
        };
        let choices: ExtensionChoices = fetched.next().map(decode).transpose()?.unwrap_or_default();
        let record = recordings::view(fetched.next());
        // Senza l'elenco degli utenti (risposta vuota) il modulo non ha il
        // campo e salva come prima.
        let linkable: Option<Vec<LinkableUserView>> = fetched
            .next()
            .filter(|value| !value.is_null())
            .map(decode)
            .transpose()?;
        let devices = &detail.devices;
        let mut intro = vec![
            "Il numero non si può cambiare: per un numero diverso crea un nuovo interno."
                .to_string(),
        ];
        intro.extend(mobile_warning(devices));
        if !choices.tls_available {
            intro.push(TLS_OFF_NOTE.to_string());
        }
        if devices.hot_desk {
            intro.push(LINKED_USER_HOT_DESK_NOTE.to_string());
        }
        let mut fields = vec![
            Field::text("display_name", "Nome")
                .with_value(detail.display_name.clone())
                .hint(NAME_HINT),
            Field::text("outbound_caller_id", "CallerID in uscita")
                .with_value(detail.outbound_caller_id.clone().unwrap_or_default())
                .max_chars(20)
                .hint(CALLER_ID_HINT),
            encryption_field(&detail.encryption),
        ];
        if let Some(linkable) = &linkable {
            fields.push(linked_user_field(
                linkable,
                detail.user.as_ref(),
                &row.number,
            ));
        }
        fields.extend(devices_fields(devices, &choices.classes));
        fields.push(webrtc_field(&detail));
        let mut overlay = form_overlay(
            intro,
            Form::new(&format!("Modifica interno {}", row.number), fields),
            Submit::Extension(Save::Update(row.number.clone())),
        );
        recordings::extend_overlay(&mut overlay, RecordTarget::Extension, record.as_ref());
        Ok(overlay)
    }

    fn extra_key(
        code: KeyCode,
        row: &ExtensionRow,
        _list: &ExtensionList,
        _filtered: bool,
    ) -> Option<Effects> {
        (code == KeyCode::Char('r')).then(|| {
            Effects::overlay(Overlay::Confirm(Confirm::new(
                format!("Rigenerare la password SIP dell'interno {}?", row.number),
                vec![REGENERATE_DESCRIPTION.to_string()],
                "rigenera",
                Then::Credentials(Box::new(Op::ExtensionRegeneratePassword {
                    number: row.number.clone(),
                })),
            )))
        })
    }

    fn extra_hints(_row: &ExtensionRow, _list: &ExtensionList, _filtered: bool) -> Vec<KeyHint> {
        vec![("r", "nuova password SIP")]
    }

    fn more_ops(key: &str) -> Vec<Op> {
        vec![
            Op::FollowMeGet {
                number: key.to_string(),
            },
            Op::SecretaryFilterGet {
                number: key.to_string(),
            },
        ]
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        follow_me::lines(follow_me::view(opened.more).as_ref())
    }

    /// La presenza, poi il filtro segretaria, dopo i passi del follow-me,
    /// come nella web.
    fn after_items(opened: &Opened<Self>, ctx: &Ctx) -> Vec<Line<'static>> {
        let permissions = permissions(ctx);
        let presence = presence_of(opened);
        let mut lines = presence::lines(
            presence.as_ref(),
            presence::writable(presence.as_ref(), &permissions),
        );
        lines.extend(secretary_filter::lines(
            secretary_filter::view(opened.more).as_ref(),
            opened.more_errors.get(1).is_some_and(Option::is_some),
        ));
        lines
    }

    fn more_ops_for(key: &str, permissions: &Permissions) -> Vec<Op> {
        let mut ops = Self::more_ops(key);
        ops.extend(presence::op(key, permissions));
        ops
    }

    /// `d` e `p` della presenza, con `Presence: Scrittura` anche senza
    /// `Extensions: Scrittura`.
    fn own_detail_key(
        event: KeyEvent,
        opened: &Opened<Self>,
        permissions: &Permissions,
    ) -> Option<DetailKey> {
        presence::key(
            event,
            opened.key,
            presence_of(opened).as_ref(),
            permissions,
            opened.cursor,
        )
    }

    fn own_detail_hints(opened: &Opened<Self>, permissions: &Permissions) -> Vec<KeyHint> {
        presence::hints(presence_of(opened).as_ref(), permissions)
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        follow_me::items(follow_me::view(opened.more).as_ref())
    }

    /// PIN per un interno, chi far entrare e "libera" per una postazione;
    /// il resto al follow-me.
    fn detail_key(event: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        let (key, detail) = (opened.key, opened.detail);
        let devices = &detail.devices;
        let number = key.to_string();
        match event.code {
            // Con la presenza a video `p` è suo: il PIN anche con `i`.
            KeyCode::Char('p' | 'i') if !devices.hot_desk => Some(DetailKey::Effects(Box::new(
                Effects::overlay(Overlay::Form(pin_form(key))),
            ))),
            KeyCode::Char('x') if !devices.hot_desk && devices.has_pin => {
                Some(DetailKey::Effects(Box::new(Effects::command(
                    Op::ExtensionClearPin { number },
                    "PIN tolto",
                ))))
            }
            KeyCode::Char('a') if devices.hot_desk => Some(DetailKey::Fetch {
                code: event.code,
                ops: vec![Op::ExtensionFormOptions],
            }),
            KeyCode::Char('l') if devices.hot_desk && devices.occupant.is_some() => {
                Some(DetailKey::Effects(Box::new(Effects::command(
                    Op::DeskLogout { desk: number },
                    format!("Postazione {key} liberata"),
                ))))
            }
            _ => secretary_filter::view(opened.more)
                .and_then(|view| secretary_filter::key(event, key, &view))
                .or_else(|| {
                    follow_me::key(event, key, &follow_me::view(opened.more)?, opened.cursor)
                }),
        }
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let devices = &opened.detail.devices;
        let mut hints = Vec::new();
        if devices.hot_desk {
            hints.push(("a", "fai entrare"));
            if devices.occupant.is_some() {
                hints.push(("l", "libera"));
            }
        } else {
            let pin = if presence_of(opened).is_some() {
                "i"
            } else {
                "p"
            };
            if devices.has_pin {
                hints.push((pin, "cambia PIN"));
                hints.push(("x", "togli PIN"));
            } else {
                hints.push((pin, "imposta PIN"));
            }
        }
        if let Some(view) = follow_me::view(opened.more) {
            hints.extend(follow_me::hints(&view, opened.cursor));
        }
        if let Some(view) = secretary_filter::view(opened.more) {
            hints.extend(secretary_filter::hints(&view));
        }
        hints
    }

    /// Chi può entrare nella postazione `key` (mai la postazione stessa).
    fn detail_fetched(code: KeyCode, opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        let key = opened.key;
        if code == KeyCode::Char('s') {
            return match secretary_filter::view(opened.more) {
                Some(view) => secretary_filter::fetched(key, &view, fetched),
                None => Effects::default(),
            };
        }
        if code != KeyCode::Char('a') {
            return match follow_me::view(opened.more) {
                Some(view) => follow_me::fetched(code, key, &view, opened.cursor, fetched),
                None => Effects::default(),
            };
        }
        let Some(fetched) = fetched.into_iter().next() else {
            return Effects::default();
        };
        let choices: ExtensionChoices = match decode(fetched) {
            Ok(choices) => choices,
            Err(error) => return Effects::notice(Notice::error(error.message)),
        };
        let options = desk_login_options(choices.desk_users, key);
        if options.is_empty() {
            return Effects::notice(Notice::error(NOBODY_MAY_ENTER));
        }
        Effects::overlay(Overlay::Form(form_overlay(
            vec![DESK_LOGIN_INTRO.to_string()],
            Form::new(
                &format!("Fai entrare nella postazione {key}"),
                vec![Field::select("user", "Interno", options).hint(DESK_USER_HINT)],
            ),
            Submit::DeskLogin(key.to_string()),
        )))
    }
}

/// La presenza letta nel dettaglio (mai per una postazione).
fn presence_of(opened: &Opened<Extensions>) -> Option<PresenceView> {
    if opened.detail.devices.hot_desk {
        return None;
    }
    presence::view(opened.more)
}

const DESK_LOGIN_INTRO: &str =
    "Entra senza PIN. Chi è dentro ora esce, e chi entra lascia la postazione in cui si trova.";
const DESK_USER_HINT: &str = "←→ per scegliere l'interno che entra.";
const DESK_NOTE: &str = "Telefoni e cellulare non si salvano.";

/// "2 telefoni".
fn phones_label(count: u8) -> String {
    if count == 1 {
        "1 telefono".to_string()
    } else {
        format!("{count} telefoni")
    }
}

/// Sezioni "Dispositivi e reperibilità" e "Accesso alle postazioni" (o
/// "Postazione condivisa") del dettaglio: mai il PIN, solo se c'è.
fn devices_lines(devices: &ExtensionDevices) -> Vec<Line<'static>> {
    let mut lines = vec![heading("Dispositivi e reperibilità")];
    lines.push(item(
        "Classe di servizio",
        devices
            .class_of_service
            .clone()
            .unwrap_or_else(|| "Nessuna: tutte le rotte".to_string()),
    ));
    if !devices.hot_desk {
        lines.push(item("Telefoni", phones_label(devices.max_devices)));
        lines.push(item(
            "Cellulare",
            match &devices.mobile_number {
                Some(number) => format!("{number} ({})", mobile_mode_label(devices.mobile_delay)),
                None => "nessuno".to_string(),
            },
        ));
    }
    if let Some(warning) = mobile_warning(devices) {
        lines.push(Line::styled(warning, error_style()));
    }
    // Per una postazione lo dice il titolo della sezione che segue.
    if !devices.hot_desk {
        lines.push(item("Postazione condivisa", "no"));
    }
    lines.push(Line::raw(""));
    if devices.hot_desk {
        lines.push(heading("Postazione condivisa"));
        lines.push(match &devices.occupant {
            Some(number) => Line::raw(match &devices.occupant_name {
                Some(name) => format!("Occupata da {number} · {name}"),
                None => format!("Occupata da {number}"),
            }),
            None => Line::raw("Libera: nessuno è entrato in questa postazione."),
        });
        lines.push(Line::styled(
            "Chi è dentro la postazione: le sue chiamate squillano qui e quelle fatte da qui escono come sue.",
            muted_style(),
        ));
    } else {
        lines.push(heading("Accesso alle postazioni"));
        lines.push(item(
            "PIN",
            if devices.has_pin {
                "impostato"
            } else {
                "non impostato"
            },
        ));
        if let Some(desk) = &devices.located_at {
            lines.push(Line::raw(format!("Nella postazione {desk}")));
        }
        lines.push(Line::styled(PIN_INTRO, muted_style()));
    }
    lines
}

/// Campi della sezione "Dispositivi e reperibilità" del modulo, con i
/// valori attuali. Le classi sono quelle del tenant più quella assegnata,
/// se l'elenco non la contiene.
fn devices_fields(devices: &ExtensionDevices, classes: &[String]) -> Vec<Field> {
    let selected = devices.class_of_service.clone().unwrap_or_default();
    let mut class_options = vec![(String::new(), "Nessuna: tutte le rotte".to_string())];
    class_options.extend(classes.iter().map(|class| (class.clone(), class.clone())));
    if !selected.is_empty() && !classes.contains(&selected) {
        class_options.push((selected.clone(), selected.clone()));
    }
    let phones = (1..=5u8)
        .map(|count| (count.to_string(), phones_label(count)))
        .collect();
    vec![
        Field::select("class_of_service", "Classe di servizio", class_options)
            .with_value(selected)
            .hint(CLASS_HINT),
        Field::select("max_devices", "Telefoni", phones)
            .with_value(devices.max_devices.to_string())
            .hint(DEVICES_HINT),
        Field::text("mobile_number", "Cellulare")
            .with_value(devices.mobile_number.clone().unwrap_or_default())
            .max_chars(40)
            .hint(MOBILE_HINT),
        Field::select(
            "hot_desk",
            "Postazione condivisa",
            vec![
                ("false".to_string(), "No".to_string()),
                ("true".to_string(), "Sì".to_string()),
            ],
        )
        .with_value(if devices.hot_desk { "true" } else { "false" })
        .hint(HOT_DESK_DESCRIPTION),
        Field::select(
            "can_record_sounds",
            CAN_RECORD_LABEL,
            vec![
                ("false".to_string(), "No".to_string()),
                ("true".to_string(), "Sì".to_string()),
            ],
        )
        .with_value(if devices.can_record_sounds {
            "true"
        } else {
            "false"
        })
        .hint(CAN_RECORD_DESCRIPTION),
        Field::text("allowed_networks", "Reti ammesse")
            .with_value(devices.allowed_networks.join(", "))
            .hint(ALLOWED_NETWORKS_HINT),
    ]
}

/// Casella «Telefono nel browser» (spec 12 §8.4, §22): stesse regole del
/// pannello. Per una postazione o un numero con lettere il suggerimento dice
/// perché non si può accendere; la scelta la rifiuta il servizio (422 sul
/// campo, mostrato come gli altri).
fn webrtc_field(detail: &ExtensionDetail) -> Field {
    let hint = if web_allowed(&detail.number, detail.devices.hot_desk) {
        WEBRTC_DESCRIPTION
    } else {
        INVALID_WEBRTC
    };
    Field::select(
        "webrtc",
        WEBRTC_LABEL,
        vec![
            ("false".to_string(), "No".to_string()),
            ("true".to_string(), "Sì".to_string()),
        ],
    )
    .with_value(if detail.webrtc { "true" } else { "false" })
    .hint(hint)
}

/// Modulo del PIN: un campo mostrato come `•`, vuoto.
/// «Nome (utente)», o il solo nome utente se manca il nome visualizzato.
fn user_label(display_name: &str, username: &str) -> String {
    if display_name.trim().is_empty() {
        username.to_string()
    } else {
        format!("{display_name} ({username})")
    }
}

/// L'utente collegato come lo mostra il dettaglio.
fn linked_user_label(user: Option<&LinkedUserView>) -> String {
    user.map_or_else(
        || LINKED_USER_NONE.to_string(),
        |user| user_label(&user.display_name, &user.username),
    )
}

/// Campo «Utente collegato»: Nessuno e gli utenti liberi o già di questo
/// interno (quelli di un altro interno non si propongono: sarebbe un 409).
fn linked_user_field(
    users: &[LinkableUserView],
    current: Option<&LinkedUserView>,
    number: &str,
) -> Field {
    let mut options = vec![(String::new(), LINKED_USER_NONE.to_string())];
    options.extend(
        users
            .iter()
            .filter(|user| user.extension.as_deref().is_none_or(|n| n == number))
            .map(|user| {
                (
                    user.id.clone(),
                    user_label(&user.display_name, &user.username),
                )
            }),
    );
    let selected = current.map(|user| user.id.clone()).unwrap_or_default();
    // Un legame attuale fuori dall'elenco resta scelto, non si perde.
    if !selected.is_empty() && !options.iter().any(|(id, _)| *id == selected) {
        options.push((selected.clone(), linked_user_label(current)));
    }
    Field::select("user_id", LINKED_USER, options)
        .with_value(selected)
        .hint(LINKED_USER_HINT)
}

fn pin_form(number: &str) -> FormOverlay {
    form_overlay(
        vec![PIN_INTRO.to_string()],
        Form::new(
            &format!("PIN dell'interno {number}"),
            vec![
                Field::password("pin", "Nuovo PIN")
                    .max_chars(8)
                    .hint(PIN_HINT),
            ],
        ),
        Submit::Pin(number.to_string()),
    )
}

/// Operazione del modulo del PIN.
pub fn pin_op(number: &str, form: &Form) -> Op {
    Op::ExtensionSetPin {
        number: number.to_string(),
        pin: Pin(form.value("pin").to_string()),
    }
}

/// Operazione di "Fai entrare".
pub fn desk_login_op(desk: &str, form: &Form) -> Op {
    Op::DeskLogin {
        desk: desk.to_string(),
        user: form.value("user").to_string(),
    }
}

pub fn desk_login_done(desk: &str, form: &Form) -> String {
    format!(
        "Interno {} entrato nella postazione {desk}",
        form.value("user")
    )
}

/// Campo «Cifratura» con i tre livelli del SIP cifrato.
fn encryption_field(current: &str) -> Field {
    let options = ENCRYPTION_CHOICES
        .iter()
        .map(|(value, label, _)| ((*value).to_string(), (*label).to_string()))
        .collect();
    Field::select("encryption", ENCRYPTION_LABEL, options)
        .with_value(current)
        .hint(MANDATORY_LIMIT_NOTE)
}

/// Spiegazione del livello scelto nel campo «Cifratura».
fn encryption_explanation(form: &Form) -> Option<String> {
    let value = form.value("encryption");
    ENCRYPTION_CHOICES
        .iter()
        .find(|(candidate, _, _)| *candidate == value)
        .map(|(_, label, text)| format!("{ENCRYPTION_LABEL} {label}: {text}"))
}

/// Sotto i campi del modulo completo: per una postazione telefoni e
/// cellulare non contano; sempre la spiegazione della cifratura scelta.
pub fn preview(form: &Form) -> Vec<String> {
    let mut lines = Vec::new();
    if form.value("hot_desk") == "true" {
        lines.push(DESK_NOTE.to_string());
    }
    lines.extend(encryption_explanation(form));
    lines
}

fn server_label(server: &Option<String>) -> String {
    server
        .clone()
        .unwrap_or_else(|| "l'indirizzo di questo server".to_string())
}

/// Operazione del modulo di un interno.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let input = |number: String| ExtensionInput {
        number,
        display_name: form.value("display_name").trim().to_string(),
        outbound_caller_id: form.value("outbound_caller_id").trim().to_string(),
        encryption: form.value("encryption").to_string(),
    };
    Ok(match save {
        Save::Create => Op::ExtensionCreate {
            input: input(form.value("number").trim().to_string()),
        },
        Save::Update(number) => {
            let save = recordings::with_options(
                Op::ExtensionSave {
                    input: Box::new(settings_input(number, form)?),
                },
                RecordTarget::Extension,
                number,
                form,
            );
            // Il legame con l'utente è un'operazione a parte: si salva dopo
            // il modulo, e solo se è cambiato.
            if form.field("user_id").is_some() {
                let user_id = form.value("user_id");
                Op::ExtensionSaveLinked {
                    save: Box::new(save),
                    number: number.clone(),
                    user_id: (!user_id.is_empty()).then(|| user_id.to_string()),
                }
            } else {
                save
            }
        }
    })
}

/// Valori del modulo completo, come li manda la web: per una postazione
/// solo i valori fissi (un telefono, nessun cellulare); il cellulare squilla
/// sempre insieme ai telefoni (il ritardo è un passo del follow-me). Il
/// resto lo controlla il servizio.
fn settings_input(number: &str, form: &Form) -> Result<ExtensionSettingsInput, ManageError> {
    let desk = form.value("hot_desk") == "true";
    // Per una postazione i valori fissi, come i campi nascosti della web.
    let device = |name: &str, typed: String| match desk_device_value(name) {
        Some(fixed) if desk => fixed.to_string(),
        _ => typed,
    };
    let max_devices = device("max_devices", form.value("max_devices").to_string());
    let mobile_number = device(
        "mobile_number",
        form.value("mobile_number").trim().to_string(),
    );
    // Le reti ammesse: ogni valore controllato e normalizzato come nella
    // web, una per riga; il testo (anche vuoto) sostituisce quelle salvate.
    let networks = parse_networks_lines(form.value("allowed_networks"))
        .map_err(|message| ManageError::at("allowed_networks", message))?;
    Ok(ExtensionSettingsInput {
        number: number.to_string(),
        display_name: form.value("display_name").trim().to_string(),
        outbound_caller_id: form.value("outbound_caller_id").trim().to_string(),
        class_of_service: form.value("class_of_service").to_string(),
        max_devices,
        mobile_number,
        mobile_mode: MOBILE_TOGETHER.to_string(),
        mobile_delay: String::new(),
        hot_desk: desk.to_string(),
        can_record_sounds: form.value("can_record_sounds").to_string(),
        allowed_networks: Some(networks.join("\n")),
        encryption: form.value("encryption").to_string(),
        // Senza la casella il browser resta com'è.
        webrtc: form.field("webrtc").map(|field| field.value == "true"),
    })
}

/// Avviso dopo il salvataggio.
pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Interno {} creato", form.value("number").trim()),
        Save::Update(number) => format!("Interno {number}: modifiche salvate"),
    }
}

/// Credenziali SIP appena create o rigenerate, mostrate una sola volta.
pub fn render_credentials(frame: &mut Frame, credentials: &SipCredentials) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let row = |label: &str, value: String| {
        Line::from(vec![
            Span::styled(format!("{label:<22}"), muted_style()),
            Span::styled(value, bold),
        ])
    };
    let lines = vec![
        Line::styled(
            format!(
                "Credenziali SIP dell'interno {} ({})",
                credentials.number, credentials.display_name
            ),
            bold,
        ),
        Line::raw(""),
        Line::styled("Copia ora la password", error_style()),
        Line::raw(
            "La password SIP non verrà più mostrata. Se la perdi dovrai rigenerarla, e il telefono andrà riconfigurato.",
        ),
        Line::raw(""),
        row(
            "Server (dominio SIP)",
            server_label(&credentials.sip_server),
        ),
        row("Porta", format!("{} (UDP o TCP)", credentials.sip_port)),
        row("Nome utente", credentials.sip_username.clone()),
        row("Password", credentials.sip_password.clone()),
        Line::raw(""),
        Line::styled(
            "Nel telefono o nel softphone usa il nome utente anche come utente di autenticazione.",
            muted_style(),
        ),
        Line::raw(""),
        Line::from(hint_spans(&[(
            "Invio",
            "chiudi (le credenziali non si vedranno più)",
        )])),
    ];
    let area = centered(frame.area(), 72, 18);
    let inner = popup(frame, area, "Credenziali SIP");
    frame.render_widget(wrapped(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_ui::pages::extensions::{WEBRTC_DESCRIPTION, WEBRTC_LABEL};
    use yggdrasil_ui::server::{INVALID_WEBRTC, RegistrationState};

    fn detail(number: &str, hot_desk: bool, webrtc: bool) -> ExtensionDetail {
        ExtensionDetail {
            user: None,
            encryption: "nessuna".into(),
            number: number.into(),
            display_name: format!("Interno {number}"),
            sip_username: format!("acme-{number}"),
            outbound_caller_id: None,
            registration: RegistrationState::Registered,
            active_calls: None,
            calls: CallsAvailability::Hidden,
            sip_server: None,
            sip_port: 5060,
            devices: ExtensionDevices {
                hot_desk,
                ..ExtensionDevices::default()
            },
            webrtc,
        }
    }

    /// Modulo con i dispositivi e la casella, come lo apre la sezione.
    fn form(detail: &ExtensionDetail) -> Form {
        let mut fields = devices_fields(&detail.devices, &[]);
        fields.push(webrtc_field(detail));
        Form::new("Modifica", fields)
    }

    #[test]
    fn webrtc_checkbox_round_trip() {
        // Acceso: la casella parte da «Sì» e torna come `Some(true)`.
        let on = detail("166", false, true);
        let mut form = form(&on);
        let field = form.field("webrtc").expect("casella");
        assert_eq!(field.label, WEBRTC_LABEL);
        assert_eq!(field.current_hint(), Some(WEBRTC_DESCRIPTION));
        assert_eq!(form.value("webrtc"), "true");
        let input = settings_input("166", &form).unwrap();
        assert_eq!(input.webrtc, Some(true));
        // Spenta nel modulo: `Some(false)`.
        form.field_mut("webrtc").unwrap().value = "false".into();
        assert_eq!(settings_input("166", &form).unwrap().webrtc, Some(false));
        // Spento all'apertura: «No».
        let off = form_off();
        assert_eq!(off.value("webrtc"), "false");
        assert_eq!(settings_input("166", &off).unwrap().webrtc, Some(false));
        // Postazione o lettere: stesse regole del pannello, il motivo nel
        // suggerimento; la scelta la rifiuta il servizio (422 sul campo).
        for blocked in [detail("200", true, false), detail("2a", false, false)] {
            let form = self::form(&blocked);
            let field = form.field("webrtc").expect("casella");
            assert_eq!(field.current_hint(), Some(INVALID_WEBRTC));
        }
        // Senza la casella (risposta di prima) il campo non viaggia.
        let without = Form::new("Modifica", devices_fields(&on.devices, &[]));
        assert_eq!(settings_input("166", &without).unwrap().webrtc, None);
    }

    fn form_off() -> Form {
        form(&detail("166", false, false))
    }
}
