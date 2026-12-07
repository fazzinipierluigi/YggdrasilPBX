//! Sezione Trunk del tenant: elenco con lo stato di registrazione o
//! d'approvazione, dettaglio con listino e limite di chiamate
//! (`ui/trunk_pricing.rs`), creazione e modifica (password mai mostrata,
//! vuota in modifica = invariata), richiesta di nuova approvazione ed
//! eliminazione, come le pagine `/{t}/admin/trunks`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::pages::manage::{REGISTRATION_UNAVAILABLE, Sort};
use yggdrasil_ui::pages::trunks::{
    BLOCKED_DESCRIPTION, CALLER_ID_HINT, DELETE_DESCRIPTION, DISPLAY_NAME_HINT, HOST_HINT,
    IP_APPROVAL_EXPLANATION, NAME_HINT, PASSWORD_NEW_HINT, PASSWORD_SET_HINT, PASSWORD_UNSET_HINT,
    PORT_HINT, USERNAME_HINT, visible_trunks, waiting_notice,
};
use yggdrasil_ui::security::{
    ENCRYPTION_CHOICES, ENCRYPTION_LABEL, MANDATORY_LIMIT_NOTE, SIP_PLAIN_PORT, SIP_TLS_PORT,
    TRUNK_TRANSPORT_LABEL, TRUNK_TRANSPORTS, encryption_label,
};
use yggdrasil_ui::server::{
    AccessLevel, DEFAULT_TRUNK_PORT, INVALID_PORT, ManageError, Permissions, TrunkDetail,
    TrunkInput, TrunkList, TrunkMode, TrunkPricingView, TrunkRow, TrunkStatus, TrunkUsage,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style, status_spans};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, PERIOD, Save, delete_confirm, fit, form_overlay, heading,
    item, permissions, registration_spans,
};
use crate::ui::shell::Section;
use crate::ui::trunk_pricing;

#[derive(Debug, Clone)]
pub struct Trunks;

/// Pallino e testo dello stato in `width` colonne (0: senza allineare).
fn status_line(status: TrunkStatus, width: usize) -> Vec<Span<'static>> {
    let ok = match status {
        TrunkStatus::Registration(state) => return registration_spans(state, width),
        TrunkStatus::Pending => None,
        TrunkStatus::Approved => Some(true),
        TrunkStatus::Rejected => Some(false),
    };
    let mut spans = status_spans(status.label(), ok);
    if width > 0
        && let Some(label) = spans.get_mut(1)
    {
        *label = Span::raw(fit(&format!(" {}", status.label()), width - 1));
    }
    spans
}

/// Modo di autenticazione con la spiegazione di ciascuno; `explain_ip`
/// aggiunge perché un trunk per IP va approvato (non per un trunk già
/// approvato, che ha il suo avviso).
fn mode_field(mode: TrunkMode, explain_ip: bool) -> Field {
    Field::select(
        "auth_mode",
        "Autenticazione",
        TrunkMode::ALL
            .iter()
            .map(|m| (m.value().to_string(), m.label().to_string()))
            .collect(),
    )
    .with_value(mode.value())
    .option_hints(
        TrunkMode::ALL
            .iter()
            .map(|m| {
                let hint = if *m == TrunkMode::Ip && explain_ip {
                    format!("{} {IP_APPROVAL_EXPLANATION}", m.description())
                } else {
                    m.description().to_string()
                };
                (m.value().to_string(), hint)
            })
            .collect(),
    )
}

/// Trasporto del trunk: UDP o TLS.
fn transport_field(current: &str) -> Field {
    let options = TRUNK_TRANSPORTS
        .iter()
        .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
        .collect();
    Field::select("transport", TRUNK_TRANSPORT_LABEL, options).with_value(current)
}

/// Cifratura del trunk, con la spiegazione di ciascun livello. Vale solo
/// con il trasporto TLS (il servizio rifiuta il resto).
fn encryption_field(current: &str) -> Field {
    let options = ENCRYPTION_CHOICES
        .iter()
        .map(|(value, label, _)| ((*value).to_string(), (*label).to_string()))
        .collect();
    let hints = ENCRYPTION_CHOICES
        .iter()
        .map(|(value, _, text)| {
            (
                (*value).to_string(),
                format!("{text} {MANDATORY_LIMIT_NOTE}"),
            )
        })
        .collect();
    Field::select("encryption", ENCRYPTION_LABEL, options)
        .with_value(current)
        .option_hints(hints)
}

/// Campi comuni a creazione e modifica, dopo il nome.
#[allow(clippy::too_many_arguments)]
fn fields(
    display_name: &str,
    mode: TrunkMode,
    explain_ip: bool,
    host: &str,
    port: u16,
    username: &str,
    password_hint: &str,
    caller_id: &str,
    transport: &str,
    encryption: &str,
) -> Vec<Field> {
    vec![
        Field::text("display_name", "Descrizione")
            .with_value(display_name)
            .hint(DISPLAY_NAME_HINT),
        mode_field(mode, explain_ip),
        Field::text("host", "Host")
            .with_value(host)
            .max_chars(253)
            .hint(HOST_HINT),
        Field::text("port", "Porta")
            .with_value(port.to_string())
            .max_chars(5)
            .hint(PORT_HINT),
        Field::text("username", "Nome utente")
            .with_value(username)
            .hint(USERNAME_HINT),
        // Mai precompilata: vuota in modifica lascia quella salvata.
        Field::password("password", "Password").hint(password_hint),
        Field::text("caller_id", "CallerID")
            .with_value(caller_id)
            .max_chars(20)
            .hint(CALLER_ID_HINT),
        transport_field(transport),
        encryption_field(encryption),
    ]
}

impl Kind for Trunks {
    type List = TrunkList;
    type Row = TrunkRow;
    type Detail = TrunkDetail;
    /// Listino e limite (`None`: il trunk non esiste più).
    type Extra = Option<TrunkPricingView>;

    const SECTION: Section = Section::Trunks;
    const LIST_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const NOUN: (&'static str, &'static str) = ("trunk", "trunk");
    const EMPTY_TITLE: &'static str = "Nessun trunk";
    const EMPTY_WRITE: &'static str =
        "Aggiungi il trunk del tuo provider SIP (tasto n) per fare e ricevere chiamate esterne.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora trunk. Chiedi a un amministratore di configurarli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.trunks
    }

    fn list_op() -> Op {
        Op::TrunksList
    }

    fn detail_op(key: &str) -> Op {
        Op::TrunkGet {
            name: key.to_string(),
        }
    }

    fn rows(list: &TrunkList) -> &[TrunkRow] {
        &list.rows
    }

    fn visible(list: &TrunkList, query: &str) -> Vec<TrunkRow> {
        visible_trunks(&list.rows, query, Sort::from_query(None))
    }

    fn key(row: &TrunkRow) -> &str {
        &row.name
    }

    fn summary(list: &TrunkList) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if !list.registration_available
            && list
                .rows
                .iter()
                .any(|row| row.auth_mode == TrunkMode::Registration)
        {
            lines.push(Line::styled(REGISTRATION_UNAVAILABLE, muted_style()));
        }
        for state in [TrunkStatus::Pending, TrunkStatus::Rejected] {
            let count = list.rows.iter().filter(|row| row.status == state).count();
            if let Some(notice) = waiting_notice(count, state) {
                lines.push(Line::styled(notice, muted_style()));
            }
        }
        lines
    }

    fn header(_list: &TrunkList) -> String {
        format!("{} {} Stato", fit("Nome", 12), fit("Host", 20))
    }

    fn row_line(row: &TrunkRow, _list: &TrunkList) -> Line<'static> {
        let mut spans = vec![Span::raw(format!(
            "{} {} ",
            fit(&row.name, 12),
            fit(&format!("{}:{}", row.host, row.port), 20),
        ))];
        spans.extend(status_line(row.status, 27));
        Line::from(spans)
    }

    fn detail_title(key: &str) -> String {
        format!("Trunk {key}")
    }

    fn detail_lines(detail: &TrunkDetail, ctx: &Ctx) -> Vec<Line<'static>> {
        let mut state = vec![Span::styled("Stato: ", muted_style())];
        state.extend(status_line(detail.status, 0));
        let mut lines = vec![Line::from(state)];
        match detail.status {
            TrunkStatus::Registration(_) => {}
            TrunkStatus::Pending => lines.push(Line::raw(
                "La piattaforma deve approvare questo trunk prima che riceva o invii chiamate: finché è in attesa, le rotte che lo usano non instradano.",
            )),
            TrunkStatus::Approved => lines.push(Line::raw(
                "La piattaforma ha approvato il trunk: è attivo. Se cambi host, porta o modo di autenticazione tornerà in attesa di approvazione.",
            )),
            TrunkStatus::Rejected => {
                lines.push(item(
                    "Motivo",
                    detail
                        .rejection_reason
                        .clone()
                        .unwrap_or_else(|| "La piattaforma non ha indicato un motivo.".to_string()),
                ));
                lines.push(Line::raw(
                    "Finché è rifiutato il trunk non riceve né invia chiamate, e le rotte che lo usano non instradano.",
                ));
                if permissions(ctx).trunks >= AccessLevel::Scrittura {
                    lines.push(Line::styled(
                        "Se hai corretto i dati del trunk, premi a per chiedere alla piattaforma di verificarlo di nuovo.",
                        muted_style(),
                    ));
                }
            }
        }
        lines.push(Line::raw(""));
        lines.push(item("Nome", detail.name.clone()));
        lines.push(item("Descrizione", detail.display_name.clone()));
        lines.push(item("Host", format!("{}:{}", detail.host, detail.port)));
        lines.push(item("Autenticazione", detail.auth_mode.label()));
        let transport = TRUNK_TRANSPORTS
            .iter()
            .find(|(value, _)| *value == detail.transport)
            .map_or_else(
                || detail.transport.clone(),
                |(_, label)| (*label).to_string(),
            );
        // La cifratura vale solo con il TLS: su UDP una riga in meno.
        lines.push(item(
            TRUNK_TRANSPORT_LABEL,
            if detail.transport == "tls" {
                format!(
                    "{transport} · {ENCRYPTION_LABEL}: {}",
                    encryption_label(&detail.encryption)
                )
            } else {
                transport
            },
        ));
        if detail.auth_mode == TrunkMode::Registration {
            lines.push(item("Nome utente", detail.username.clone()));
            lines.push(item(
                "Password",
                if detail.password_set {
                    "Impostata (non viene mai mostrata)"
                } else {
                    "Nessuna password salvata"
                },
            ));
        }
        lines.push(item(
            "CallerID",
            detail.caller_id.clone().unwrap_or_else(|| "—".to_string()),
        ));
        if let Some(usage) = &detail.used_by {
            lines.push(Line::raw(""));
            lines.push(heading("Rotte che usano il trunk"));
            if usage.is_empty() {
                lines.push(Line::raw("  Nessuna rotta usa questo trunk."));
            } else {
                if !detail.status.is_active() {
                    lines.push(Line::raw(
                        "  Finché il trunk non è attivo queste rotte non instradano chiamate.",
                    ));
                }
                if !usage.outbound.is_empty() {
                    lines.push(item("  In uscita", usage.outbound.join(", ")));
                }
                if !usage.inbound.is_empty() {
                    lines.push(item("  In entrata", usage.inbound.join(", ")));
                }
            }
        }
        lines
    }

    fn extra_op(key: &str) -> Option<Op> {
        Some(Op::TrunkPricing {
            name: key.to_string(),
        })
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        trunk_pricing::lines(pricing(opened))
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        trunk_pricing::items(pricing(opened))
    }

    fn after_items(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        vec![
            Line::raw(""),
            item(
                "Accetta numeri non miei",
                if opened.detail.accepts_foreign_cli {
                    "sì"
                } else {
                    "no"
                },
            ),
        ]
    }

    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        if key.code == KeyCode::Char('c') {
            return Some(DetailKey::Effects(Box::new(Effects::overlay(
                Overlay::Confirm(foreign_cli_confirm(opened.key, opened.detail)),
            ))));
        }
        trunk_pricing::key(key, opened.key, pricing(opened)?, opened.cursor)
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let mut hints: Vec<KeyHint> = Vec::new();
        if pricing(opened).is_some() {
            hints.extend(trunk_pricing::hints(opened.cursor));
        }
        hints.push(("c", "numeri non miei"));
        hints
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Op::TrunkBlockers {
            name: key.to_string(),
        })
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let usage: TrunkUsage = blockers
            .and_then(|value| decode(value).ok())
            .unwrap_or_default();
        delete_confirm(DeleteInfo {
            question: format!("Eliminare il trunk {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "il trunk",
            inbound: usage.inbound,
            outbound: usage.outbound,
            hidden: usage.hidden_routes,
            blocked_description: Some(BLOCKED_DESCRIPTION),
            warning: None,
            op: Op::TrunkDelete {
                name: key.to_string(),
            },
            done: format!("Trunk {key} eliminato"),
        })
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let mut all = vec![Field::text("name", "Nome").max_chars(64).hint(NAME_HINT)];
        all.extend(fields(
            "",
            TrunkMode::Registration,
            true,
            "",
            DEFAULT_TRUNK_PORT,
            "",
            PASSWORD_NEW_HINT,
            "",
            "udp",
            "nessuna",
        ));
        Ok(form_overlay(
            Vec::new(),
            Form::new("Nuovo trunk", all),
            Submit::Trunk(Save::Create),
        ))
    }

    /// In modifica servono i dati del dettaglio (nome utente, password
    /// impostata).
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key)]
    }

    fn edit_form(row: &TrunkRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let fetched = fetched.into_iter().next();
        let detail: Option<TrunkDetail> = fetched.map(decode).transpose()?.flatten();
        let Some(detail) = detail else {
            return Err(ManageError::general(yggdrasil_ui::server::NOT_FOUND));
        };
        let hint = if detail.password_set {
            PASSWORD_SET_HINT
        } else {
            PASSWORD_UNSET_HINT
        };
        let approved = detail.status == TrunkStatus::Approved;
        let intro = if approved {
            "Il trunk è approvato: cambiare host, porta o modo di autenticazione lo riporta in attesa di approvazione, e intanto non riceve né invia chiamate.".to_string()
        } else {
            "Il nome non si può cambiare: è il riferimento usato dalle rotte.".to_string()
        };
        Ok(form_overlay(
            vec![intro],
            Form::new(
                &format!("Modifica trunk {}", row.name),
                fields(
                    &detail.display_name,
                    detail.auth_mode,
                    !approved,
                    &detail.host,
                    detail.port,
                    &detail.username,
                    hint,
                    detail.caller_id.as_deref().unwrap_or_default(),
                    &detail.transport,
                    &detail.encryption,
                ),
            ),
            Submit::Trunk(Save::Update(row.name.clone())),
        ))
    }

    fn extra_key(
        code: KeyCode,
        row: &TrunkRow,
        _list: &TrunkList,
        _filtered: bool,
    ) -> Option<Effects> {
        (code == KeyCode::Char('a') && row.status == TrunkStatus::Rejected).then(|| {
            Effects::command(
                Op::TrunkRequestApproval {
                    name: row.name.clone(),
                },
                format!("Trunk {}: nuova approvazione richiesta", row.name),
            )
        })
    }

    fn extra_hints(row: &TrunkRow, _list: &TrunkList, _filtered: bool) -> Vec<KeyHint> {
        if row.status == TrunkStatus::Rejected {
            vec![("a", "nuova verifica")]
        } else {
            Vec::new()
        }
    }
}

/// Conferma del cambio di «Accetta numeri non miei».
fn foreign_cli_confirm(name: &str, detail: &TrunkDetail) -> Confirm {
    let accepts = !detail.accepts_foreign_cli;
    let (question, text, verb) = if accepts {
        (
            format!("Il trunk {name} accetta numeri non suoi?"),
            "Sulle uscite esterne il trunk riceverà il numero di chi chiama: attivalo solo se l'operatore lo consente.",
            "attiva",
        )
    } else {
        (
            format!("Il trunk {name} non accetta più numeri non suoi?"),
            "Le uscite esterne useranno il numero dell'interno o il CallerID della rotta: senza, verranno rifiutate.",
            "disattiva",
        )
    };
    Confirm::new(
        question,
        vec![text.to_string()],
        verb,
        Then::Call {
            op: Box::new(Op::TrunkForeignCliSet {
                name: name.to_string(),
                accepts,
            }),
            done: format!("Trunk {name}: impostazione salvata"),
        },
    )
}

/// Listino e limite letti.
fn pricing<'a>(opened: &Opened<'a, Trunks>) -> Option<&'a TrunkPricingView> {
    opened.extra.and_then(Option::as_ref)
}

/// Porta del modulo: un intero da 1 a 65535 (come il campo numerico della
/// web), altrimenti l'errore del campo senza inviare nulla.
fn port_value(form: &Form) -> Result<String, ManageError> {
    let port = form.value("port").trim();
    match port.parse::<u16>() {
        Ok(value) if value > 0 => Ok(value.to_string()),
        _ => Err(ManageError::at("port", INVALID_PORT)),
    }
}

/// Col trasporto TLS la porta in chiaro diventa quella del TLS (come nel
/// modulo della web); ogni altra porta, scritta a mano, resta com'è.
fn port_for_transport(port: String, transport: &str) -> String {
    if transport == "tls" && port == SIP_PLAIN_PORT.to_string() {
        SIP_TLS_PORT.to_string()
    } else {
        port
    }
}

/// Operazione del modulo di un trunk.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let port = port_for_transport(port_value(form)?, form.value("transport"));
    let input = |name: String| TrunkInput {
        name,
        display_name: form.value("display_name").trim().to_string(),
        host: form.value("host").trim().to_string(),
        port: port.clone(),
        auth_mode: form.value("auth_mode").to_string(),
        username: form.value("username").trim().to_string(),
        password: form.value("password").to_string(),
        caller_id: form.value("caller_id").trim().to_string(),
        transport: form.value("transport").to_string(),
        encryption: form.value("encryption").to_string(),
    };
    Ok(match save {
        Save::Create => Op::TrunkCreate {
            input: input(form.value("name").trim().to_string()),
        },
        Save::Update(name) => Op::TrunkUpdate {
            input: input(name.clone()),
        },
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Trunk {} creato", form.value("name").trim()),
        Save::Update(name) => format!("Trunk {name}: modifiche salvate"),
    }
}
