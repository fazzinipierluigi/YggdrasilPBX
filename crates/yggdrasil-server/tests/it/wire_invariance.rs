//! Prove di invarianza del Task 11 (tipi condivisi in `yggdrasil-wire`):
//! `Timestamp` scrive le date come `bson::DateTime`, la REST v1 accetta un
//! MAC con spazi ai bordi, e lo schema OpenAPI servito si confronta con il
//! dump di riferimento preso sul codice di partenza (task W2-W6).

use crate::config_v1::{config_fixture, send};

use axum::http::{Request, StatusCode};
use mongodb::bson;
use serde_json::json;
use std::path::PathBuf;
use tower::ServiceExt;
use yggdrasil_wire::Timestamp;

/// Dump dello schema OpenAPI sul commit base del Task 11 (27c3531), scritto
/// da `write_openapi_reference`. Relativo alla radice del workspace.
pub const OPENAPI_REFERENCE: &str = "target/tmp/openapi-before.json";

/// Percorso assoluto di [`OPENAPI_REFERENCE`].
pub fn openapi_reference_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(OPENAPI_REFERENCE)
}

/// Schema servito da `/api/v1/openapi.json`, normalizzato con
/// `serde_json::to_string_pretty`. Nessun accesso a MongoDB: lo stato ha
/// un indirizzo che non risponde e la rotta non lo legge.
pub async fn openapi_dump() -> String {
    let state = yggdrasil_server::AppState::for_tests(
        yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
            .await
            .unwrap(),
    );
    let response = yggdrasil_server::api_v1::router(state)
        .oneshot(
            Request::builder()
                .uri("/api/v1/openapi.json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 24)
        .await
        .unwrap();
    let document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    serde_json::to_string_pretty(&document).unwrap()
}

/// Scrive il dump di riferimento. Da lanciare sul commit base del Task 11
/// (`--run-ignored only`): i task W2-W6 confrontano con questo file.
#[tokio::test]
#[ignore = "si lancia a mano sul codice di partenza"]
async fn write_openapi_reference() {
    let path = openapi_reference_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, openapi_dump().await).unwrap();
}

/// Lo schema OpenAPI di `Destination`, `DestinationKind` e `Greeting` dopo lo
/// spostamento in `yggdrasil-wire` (Task 2 della Fase 5, pezzo 2) è quello di
/// prima, preso dal dump di riferimento sul commit di partenza, salvo i
/// valori nuovi `actuator` (pezzo 2) e `dynamic_route` (pezzo 3) di
/// `DestinationKind`.
#[tokio::test]
async fn destination_schemas_unchanged_except_new_kinds() {
    let document: serde_json::Value = serde_json::from_str(&openapi_dump().await).unwrap();
    let schemas = &document["components"]["schemas"];
    assert_eq!(
        schemas["Destination"],
        json!({
            "type": "object",
            "required": ["kind", "number"],
            "properties": {
                "greeting": {
                    "oneOf": [
                        { "type": "null" },
                        {
                            "$ref": "#/components/schemas/Greeting",
                            "description": "Solo per `voicemail`: quale saluto. Assente nei documenti precedenti\ne non scritto quando manca (vale «non disponibile»)."
                        }
                    ]
                },
                "kind": { "$ref": "#/components/schemas/DestinationKind" },
                "number": { "type": "string" },
                "priority": {
                    "type": ["integer", "null"],
                    "format": "int32",
                    "description": "Solo per `queue` ([`QUEUE_PRIORITY_RANGE`]). Assente nei documenti\ndel pezzo 2 e non scritto quando manca: il documento resta uguale.",
                    "minimum": 0
                }
            }
        })
    );
    assert_eq!(
        schemas["DestinationKind"],
        json!({
            "type": "string",
            "description": "Tipo di destinazione. `number` di [`Destination`] porta il numero o il\nnome dell'elemento; i valori su MongoDB sono quelli di serde, in\nsnake_case, e un tipo nuovo (per esempio `voicemail`) si aggiunge senza\nmigrare i documenti.",
            "enum": [
                "extension", "queue", "ivr", "ring_group", "sound", "hangup", "external",
                "voicemail", "voicemail_main", "conference", "actuator", "dynamic_route"
            ]
        })
    );
    assert_eq!(
        schemas["Greeting"],
        json!({
            "type": "string",
            "description": "Saluto della destinazione `voicemail`: i comandi `u`, `b` e `s` di\n`VoiceMail()`.",
            "enum": ["unavailable", "busy", "none"]
        })
    );
}

/// Stesso testo di `bson::DateTime::try_to_rfc3339_string`, con e senza
/// millisecondi, prima del 1970 e all'ultimo millisecondo del 9999.
#[test]
fn timestamp_matches_bson() {
    for ms in [
        0,
        1_700_000_000_000,
        1_700_000_000_123,
        1_700_000_000_120,
        1_700_000_000_100,
        -1_000,
        -1,
        253_402_300_799_999,
    ] {
        let expected = format!(
            "\"{}\"",
            bson::DateTime::from_millis(ms)
                .try_to_rfc3339_string()
                .unwrap()
        );
        let text = serde_json::to_string(&Timestamp(ms)).unwrap();
        assert_eq!(text, expected, "{ms}");
        assert_eq!(
            serde_json::from_str::<Timestamp>(&text).unwrap(),
            Timestamp(ms),
            "{ms}"
        );
    }
    assert_eq!(serde_json::to_string(&None::<Timestamp>).unwrap(), "null");
    // Dove bson non sa scrivere la data, nemmeno `Timestamp`.
    for ms in [253_402_300_800_000, i64::MIN, i64::MAX] {
        assert!(
            bson::DateTime::from_millis(ms)
                .try_to_rfc3339_string()
                .is_err(),
            "{ms}"
        );
        assert!(serde_json::to_string(&Timestamp(ms)).is_err(), "{ms}");
    }
}

/// Un MAC scritto da un utente con spazi ai bordi è accettato dalla REST
/// (decisione 8 della spec: l'unico cambio ammesso, il più permissivo).
#[tokio::test]
async fn rest_mac_with_spaces_is_accepted() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let body = json!({
        "mac": " 80:5e:c0:aa:16:01 ",
        "vendor": "yealink",
        "model": "T54W",
        "extension": null,
        "label": "Reception",
    });
    let reply = send(&router, "POST", "/api/v1/phones", &admin, Some(body)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["mac"], "80:5e:c0:aa:16:01", "{}", reply.body);
}

// ------------------------------------------------- dominio telefoni (W2) ----

mod phones {
    use mongodb::bson::DateTime;
    use yggdrasil_server::services::phones::{
        DirectoryFetchView, DirectoryUrlView, FetchView, FileTemplateKind, FirmwareDetail,
        KeysSource, LineView, PhoneDetail, PhoneDirectoryView, PhoneRow, PhoneWarning,
        ProvisioningView, RefusedView, SrtpView, UnknownRow,
    };
    use yggdrasil_server::services::timestamp;
    use yggdrasil_telephony::provisioning::dhcp::DhcpHint;
    use yggdrasil_telephony::provisioning::{
        EffectiveSettings, ExtraLine, FetchScheme, FirmwareSource, FirmwareStatus, FirmwareWarning,
        KeyWarning, PhoneOverrides, ProvLanguage, RefusedReason, Ringtone, TimeFormat, Transport,
        Vendor,
    };
    use yggdrasil_wire::Timestamp;

    /// Data come la mette il servizio nella vista: la data di MongoDB
    /// convertita con `services::timestamp` (`None` fuori dagli anni 0-9999).
    fn at(ms: i64) -> Option<Timestamp> {
        timestamp(DateTime::from_millis(ms))
    }

    /// Senza millisecondi, con millisecondi, fuori dagli anni 0-9999 (`null`).
    const WHOLE: i64 = 1_700_000_000_000;
    const MILLIS: i64 = 1_700_000_000_123;
    const OUT_OF_RANGE: i64 = 253_402_300_800_000;

    fn pretty<T: serde::Serialize>(value: &T) -> String {
        serde_json::to_string_pretty(value).unwrap()
    }

    fn row_full() -> PhoneRow {
        PhoneRow {
            mac: "80:5e:c0:aa:16:01".into(),
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            extension: Some("190".into()),
            label: Some("Reception".into()),
            last_fetch_at: at(WHOLE),
            last_fetch_ip: Some("192.168.1.50".into()),
            last_fetch_scheme: Some(FetchScheme::Https),
            last_directory_at: at(MILLIS),
        }
    }

    fn row_none() -> PhoneRow {
        PhoneRow {
            mac: "00:04:13:aa:16:02".into(),
            vendor: Vendor::Snom,
            model: "D785".into(),
            extension: None,
            label: None,
            last_fetch_at: at(OUT_OF_RANGE),
            last_fetch_ip: None,
            last_fetch_scheme: None,
            last_directory_at: None,
        }
    }

    fn fetch_full() -> FetchView {
        FetchView {
            at: at(MILLIS),
            ip: "192.168.1.50".into(),
            file: "y000000000108.cfg".into(),
            user_agent: "Yealink SIP-T54W 108.86.0.45".into(),
            scheme: FetchScheme::Https,
        }
    }

    fn fetch_none() -> FetchView {
        FetchView {
            at: None,
            ip: "10.0.0.9".into(),
            file: "snomD785.htm".into(),
            user_agent: "snom".into(),
            scheme: FetchScheme::Tftp,
        }
    }

    fn refused_full() -> RefusedView {
        RefusedView {
            at: at(WHOLE),
            ip: "203.0.113.7".into(),
            reason: Some(RefusedReason::SecureConfigOverHttp),
        }
    }

    fn refused_none() -> RefusedView {
        RefusedView {
            at: None,
            ip: "203.0.113.8".into(),
            reason: None,
        }
    }

    fn line() -> LineView {
        LineView {
            line: 1,
            extension: "190".into(),
            transport: Transport::Tls,
            port: 5061,
            srtp: SrtpView::Mandatory,
        }
    }

    fn directory_fetch_full() -> DirectoryFetchView {
        DirectoryFetchView {
            at: at(MILLIS),
            ip: "192.168.1.50".into(),
            format: "yealink".into(),
            scheme: FetchScheme::Http,
            entries: 42,
            truncated: true,
            search: false,
            unchanged: true,
        }
    }

    fn directory_fetch_none() -> DirectoryFetchView {
        DirectoryFetchView {
            at: None,
            ..directory_fetch_full()
        }
    }

    fn directory_url() -> DirectoryUrlView {
        DirectoryUrlView {
            name: "directory.json".into(),
            url: "https://pbx.example.org/_prov/<token>/directory/directory.json".into(),
        }
    }

    fn directory() -> PhoneDirectoryView {
        PhoneDirectoryView {
            formats: vec![directory_url()],
        }
    }

    fn detail_full() -> PhoneDetail {
        PhoneDetail {
            phone: row_full(),
            transport: Transport::Tls,
            last_fetch: Some(fetch_full()),
            last_refused: Some(refused_full()),
            warnings: vec![
                PhoneWarning::ProvisioningOff,
                PhoneWarning::FetchedOverHttp,
                PhoneWarning::OutsideAllowedNetworks,
                PhoneWarning::NeverFetched,
                PhoneWarning::TemplateInvalid,
                PhoneWarning::SecureConfigRefused,
                PhoneWarning::CertificateHostMismatch,
                PhoneWarning::DirectoryTruncated,
                PhoneWarning::DirectoryNeverFetched,
                PhoneWarning::Key(KeyWarning::Orphan {
                    module: 0,
                    index: 3,
                    reason: "interno sparito".into(),
                }),
                PhoneWarning::Key(KeyWarning::LineWithoutExtension { index: 2, line: 2 }),
                PhoneWarning::Key(KeyWarning::ModuleNotMounted { module: 1 }),
                PhoneWarning::Key(KeyWarning::QueueCodeWithoutQueues { index: 5 }),
                PhoneWarning::Firmware(FirmwareWarning::Missing {
                    version: "108.86.0.45".into(),
                }),
            ],
            lines: vec![line()],
            extra_lines: vec![ExtraLine {
                line: 2,
                extension: "191".into(),
            }],
            expansion_modules: 2,
            overrides: PhoneOverrides {
                language: Some(ProvLanguage::En),
                timezone: Some("Europe/London".into()),
                time_format: Some(TimeFormat::H12),
                ringtone: Some(Ringtone::Ring3),
            },
            effective: EffectiveSettings {
                language: ProvLanguage::En,
                timezone: "Europe/London".into(),
                time_format: Some(TimeFormat::H12),
                ringtone: Ringtone::Ring3,
            },
            keys_source: KeysSource::Custom,
            file_template: FileTemplateKind::Replace,
            firmware: FirmwareDetail {
                desired: Some("108.86.0.45".into()),
                source: FirmwareSource::Tenant,
                current: Some("108.86.0.40".into()),
                status: FirmwareStatus::DaAggiornare,
            },
            last_directory: Some(directory_fetch_full()),
            directory: Some(directory()),
        }
    }

    fn detail_none() -> PhoneDetail {
        PhoneDetail {
            phone: row_none(),
            transport: Transport::Udp,
            last_fetch: None,
            last_refused: None,
            warnings: vec![],
            lines: vec![],
            extra_lines: vec![],
            expansion_modules: 0,
            overrides: PhoneOverrides::default(),
            effective: EffectiveSettings {
                language: ProvLanguage::It,
                timezone: "Europe/Rome".into(),
                time_format: None,
                ringtone: Ringtone::Default,
            },
            keys_source: KeysSource::None,
            file_template: FileTemplateKind::None,
            firmware: FirmwareDetail {
                desired: None,
                source: FirmwareSource::None,
                current: None,
                status: FirmwareStatus::Sconosciuto,
            },
            last_directory: None,
            directory: None,
        }
    }

    fn settings_full() -> ProvisioningView {
        ProvisioningView {
            url: Some("https://pbx.example.org/_prov/0123456789abcdef0123456789abcdef/".into()),
            url_masked: false,
            tftp_url: Some("tftp://sip.example.org:69/0123456789abcdef0123456789abcdef/".into()),
            dhcp: vec![DhcpHint {
                option: 66,
                vendors: vec![Vendor::Snom, Vendor::Yealink],
                value: "https://pbx.example.org/_prov/0123456789abcdef0123456789abcdef/".into(),
                note: "URL HTTPS del tenant.".into(),
                assumption: true,
            }],
            enabled: true,
            previous_until: at(MILLIS),
            sip_host: Some("sip.example.org".into()),
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec!["192.168.1.0/24".into()],
            timezone: Some("Europe/Rome".into()),
            time_format: Some(TimeFormat::H24),
            ringtone: Ringtone::Ring1,
        }
    }

    fn settings_none() -> ProvisioningView {
        ProvisioningView {
            url: None,
            url_masked: true,
            tftp_url: None,
            dhcp: vec![],
            enabled: false,
            previous_until: None,
            sip_host: None,
            resync_min: 1440,
            language: ProvLanguage::En,
            networks: vec![],
            timezone: None,
            time_format: None,
            ringtone: Ringtone::Default,
        }
    }

    fn unknown_full() -> UnknownRow {
        UnknownRow {
            mac: "80:5e:c0:aa:16:09".into(),
            vendor_hint: Some(Vendor::Yealink),
            model_hint: Some("T54W".into()),
            ip: "192.168.1.77".into(),
            user_agent: "Yealink SIP-T54W 108.86.0.45".into(),
            first_seen: at(WHOLE),
            last_seen: at(MILLIS),
            count: 3,
        }
    }

    fn unknown_none() -> UnknownRow {
        UnknownRow {
            mac: "80:5e:c0:aa:16:0a".into(),
            vendor_hint: None,
            model_hint: None,
            ip: "192.168.1.78".into(),
            user_agent: String::new(),
            first_seen: None,
            last_seen: at(OUT_OF_RANGE),
            count: 1,
        }
    }

    // JSON atteso, scritto sul codice di partenza (e2f491f). Le date: senza
    // millisecondi, con millisecondi, `null` per `None` e per una data fuori
    // dagli anni 0-9999.

    const ROW_FULL: &str = r#"{
  "mac": "80:5e:c0:aa:16:01",
  "vendor": "yealink",
  "model": "T54W",
  "extension": "190",
  "label": "Reception",
  "last_fetch_at": "2023-11-14T22:13:20Z",
  "last_fetch_ip": "192.168.1.50",
  "last_fetch_scheme": "https",
  "last_directory_at": "2023-11-14T22:13:20.123Z"
}"#;

    const ROW_NONE: &str = r#"{
  "mac": "00:04:13:aa:16:02",
  "vendor": "snom",
  "model": "D785",
  "extension": null,
  "label": null,
  "last_fetch_at": null,
  "last_fetch_ip": null,
  "last_fetch_scheme": null,
  "last_directory_at": null
}"#;

    const FETCH_FULL: &str = r#"{
  "at": "2023-11-14T22:13:20.123Z",
  "ip": "192.168.1.50",
  "file": "y000000000108.cfg",
  "user_agent": "Yealink SIP-T54W 108.86.0.45",
  "scheme": "https"
}"#;

    const FETCH_NONE: &str = r#"{
  "at": null,
  "ip": "10.0.0.9",
  "file": "snomD785.htm",
  "user_agent": "snom",
  "scheme": "tftp"
}"#;

    const REFUSED_FULL: &str = r#"{
  "at": "2023-11-14T22:13:20Z",
  "ip": "203.0.113.7",
  "reason": "secure_config_over_http"
}"#;

    const REFUSED_NONE: &str = r#"{
  "at": null,
  "ip": "203.0.113.8",
  "reason": null
}"#;

    const LINE: &str = r#"{
  "line": 1,
  "extension": "190",
  "transport": "tls",
  "port": 5061,
  "srtp": "mandatory"
}"#;

    const DIRECTORY_FETCH_FULL: &str = r#"{
  "at": "2023-11-14T22:13:20.123Z",
  "ip": "192.168.1.50",
  "format": "yealink",
  "scheme": "http",
  "entries": 42,
  "truncated": true,
  "search": false,
  "unchanged": true
}"#;

    const DIRECTORY_FETCH_NONE: &str = r#"{
  "at": null,
  "ip": "192.168.1.50",
  "format": "yealink",
  "scheme": "http",
  "entries": 42,
  "truncated": true,
  "search": false,
  "unchanged": true
}"#;

    const DIRECTORY_URL: &str = r#"{
  "name": "directory.json",
  "url": "https://pbx.example.org/_prov/<token>/directory/directory.json"
}"#;

    const DIRECTORY: &str = r#"{
  "formats": [
    {
      "name": "directory.json",
      "url": "https://pbx.example.org/_prov/<token>/directory/directory.json"
    }
  ]
}"#;

    const DETAIL_FULL: &str = r#"{
  "phone": {
    "mac": "80:5e:c0:aa:16:01",
    "vendor": "yealink",
    "model": "T54W",
    "extension": "190",
    "label": "Reception",
    "last_fetch_at": "2023-11-14T22:13:20Z",
    "last_fetch_ip": "192.168.1.50",
    "last_fetch_scheme": "https",
    "last_directory_at": "2023-11-14T22:13:20.123Z"
  },
  "transport": "tls",
  "last_fetch": {
    "at": "2023-11-14T22:13:20.123Z",
    "ip": "192.168.1.50",
    "file": "y000000000108.cfg",
    "user_agent": "Yealink SIP-T54W 108.86.0.45",
    "scheme": "https"
  },
  "last_refused": {
    "at": "2023-11-14T22:13:20Z",
    "ip": "203.0.113.7",
    "reason": "secure_config_over_http"
  },
  "warnings": [
    "provisioning_spento",
    "scaricato_in_http",
    "fuori_reti_ammesse",
    "mai_scaricato",
    "file_personalizzato_non_valido",
    "cifrato_rifiutato_in_chiaro",
    "certificato_non_copre_host",
    "rubrica_tagliata",
    "rubrica_mai_scaricata",
    {
      "type": "tasto_orfano",
      "module": 0,
      "index": 3,
      "reason": "interno sparito"
    },
    {
      "type": "linea_senza_interno",
      "index": 2,
      "line": 2
    },
    {
      "type": "modulo_non_montato",
      "module": 1
    },
    {
      "type": "codice_coda_senza_code",
      "index": 5
    },
    {
      "type": "firmware_mancante",
      "version": "108.86.0.45"
    }
  ],
  "lines": [
    {
      "line": 1,
      "extension": "190",
      "transport": "tls",
      "port": 5061,
      "srtp": "mandatory"
    }
  ],
  "extra_lines": [
    {
      "line": 2,
      "extension": "191"
    }
  ],
  "expansion_modules": 2,
  "overrides": {
    "language": "en",
    "timezone": "Europe/London",
    "time_format": "h12",
    "ringtone": "ring3"
  },
  "effective": {
    "language": "en",
    "timezone": "Europe/London",
    "time_format": "h12",
    "ringtone": "ring3"
  },
  "keys_source": "custom",
  "file_template": "replace",
  "firmware": {
    "desired": "108.86.0.45",
    "source": "tenant",
    "current": "108.86.0.40",
    "status": "da_aggiornare"
  },
  "last_directory": {
    "at": "2023-11-14T22:13:20.123Z",
    "ip": "192.168.1.50",
    "format": "yealink",
    "scheme": "http",
    "entries": 42,
    "truncated": true,
    "search": false,
    "unchanged": true
  },
  "directory": {
    "formats": [
      {
        "name": "directory.json",
        "url": "https://pbx.example.org/_prov/<token>/directory/directory.json"
      }
    ]
  }
}"#;

    const DETAIL_NONE: &str = r#"{
  "phone": {
    "mac": "00:04:13:aa:16:02",
    "vendor": "snom",
    "model": "D785",
    "extension": null,
    "label": null,
    "last_fetch_at": null,
    "last_fetch_ip": null,
    "last_fetch_scheme": null,
    "last_directory_at": null
  },
  "transport": "udp",
  "last_fetch": null,
  "last_refused": null,
  "warnings": [],
  "lines": [],
  "extra_lines": [],
  "expansion_modules": 0,
  "overrides": {
    "language": null,
    "timezone": null,
    "time_format": null,
    "ringtone": null
  },
  "effective": {
    "language": "it",
    "timezone": "Europe/Rome",
    "time_format": null,
    "ringtone": "default"
  },
  "keys_source": "none",
  "file_template": "none",
  "firmware": {
    "desired": null,
    "source": "none",
    "current": null,
    "status": "sconosciuto"
  },
  "last_directory": null,
  "directory": null
}"#;

    const SETTINGS_FULL: &str = r#"{
  "url": "https://pbx.example.org/_prov/0123456789abcdef0123456789abcdef/",
  "url_masked": false,
  "tftp_url": "tftp://sip.example.org:69/0123456789abcdef0123456789abcdef/",
  "dhcp": [
    {
      "option": 66,
      "vendors": [
        "snom",
        "yealink"
      ],
      "value": "https://pbx.example.org/_prov/0123456789abcdef0123456789abcdef/",
      "note": "URL HTTPS del tenant.",
      "assumption": true
    }
  ],
  "enabled": true,
  "previous_until": "2023-11-14T22:13:20.123Z",
  "sip_host": "sip.example.org",
  "resync_min": 60,
  "language": "it",
  "networks": [
    "192.168.1.0/24"
  ],
  "timezone": "Europe/Rome",
  "time_format": "h24",
  "ringtone": "ring1"
}"#;

    const SETTINGS_NONE: &str = r#"{
  "url": null,
  "url_masked": true,
  "tftp_url": null,
  "dhcp": [],
  "enabled": false,
  "previous_until": null,
  "sip_host": null,
  "resync_min": 1440,
  "language": "en",
  "networks": [],
  "timezone": null,
  "time_format": null,
  "ringtone": "default"
}"#;

    const UNKNOWN_FULL: &str = r#"{
  "mac": "80:5e:c0:aa:16:09",
  "vendor_hint": "yealink",
  "model_hint": "T54W",
  "ip": "192.168.1.77",
  "user_agent": "Yealink SIP-T54W 108.86.0.45",
  "first_seen": "2023-11-14T22:13:20Z",
  "last_seen": "2023-11-14T22:13:20.123Z",
  "count": 3
}"#;

    const UNKNOWN_NONE: &str = r#"{
  "mac": "80:5e:c0:aa:16:0a",
  "vendor_hint": null,
  "model_hint": null,
  "ip": "192.168.1.78",
  "user_agent": "",
  "first_seen": null,
  "last_seen": null,
  "count": 1
}"#;

    /// Il JSON di ogni tipo dei telefoni, pieno e con gli `Option` a `None`,
    /// resta quello scritto qui (REST v1 e canale della TUI).
    #[test]
    fn phones_json_unchanged() {
        let cases = [
            ("row_full", pretty(&row_full()), ROW_FULL),
            ("row_none", pretty(&row_none()), ROW_NONE),
            ("fetch_full", pretty(&fetch_full()), FETCH_FULL),
            ("fetch_none", pretty(&fetch_none()), FETCH_NONE),
            ("refused_full", pretty(&refused_full()), REFUSED_FULL),
            ("refused_none", pretty(&refused_none()), REFUSED_NONE),
            ("line", pretty(&line()), LINE),
            (
                "directory_fetch_full",
                pretty(&directory_fetch_full()),
                DIRECTORY_FETCH_FULL,
            ),
            (
                "directory_fetch_none",
                pretty(&directory_fetch_none()),
                DIRECTORY_FETCH_NONE,
            ),
            ("directory_url", pretty(&directory_url()), DIRECTORY_URL),
            ("directory", pretty(&directory()), DIRECTORY),
            ("detail_full", pretty(&detail_full()), DETAIL_FULL),
            ("detail_none", pretty(&detail_none()), DETAIL_NONE),
            ("settings_full", pretty(&settings_full()), SETTINGS_FULL),
            ("settings_none", pretty(&settings_none()), SETTINGS_NONE),
            ("unknown_full", pretty(&unknown_full()), UNKNOWN_FULL),
            ("unknown_none", pretty(&unknown_none()), UNKNOWN_NONE),
        ];
        for (name, text, expected) in cases {
            assert_eq!(text, expected, "{name}");
        }
    }
}

// ---------------------------- file, tasti, firmware, provisioning (W3) ----

/// Date e stampa comuni ai moduli del W3: le stesse del dominio telefoni.
mod w3 {
    use mongodb::bson::DateTime;
    use yggdrasil_server::services::timestamp;
    use yggdrasil_wire::Timestamp;

    /// Senza millisecondi, con millisecondi, fuori dagli anni 0-9999 (`null`).
    pub const WHOLE: i64 = 1_700_000_000_000;
    pub const MILLIS: i64 = 1_700_000_000_123;
    pub const OUT_OF_RANGE: i64 = 253_402_300_800_000;

    /// Data come la mette il servizio nella vista: la data di MongoDB
    /// convertita con `services::timestamp` (`None` fuori dagli anni 0-9999).
    pub fn at(ms: i64) -> Option<Timestamp> {
        timestamp(DateTime::from_millis(ms))
    }

    pub fn pretty<T: serde::Serialize>(value: &T) -> String {
        serde_json::to_string_pretty(value).unwrap()
    }

    pub fn check(cases: &[(&str, String, &str)]) {
        for (name, text, expected) in cases {
            assert_eq!(text, expected, "{name}");
        }
    }
}

mod phone_files {
    // JSON atteso, scritto sul codice di partenza (96b1b75).
    const ROW_FULL: &str = r#"{
  "vendor": "yealink",
  "model": "T54W",
  "mode": "extra",
  "updated_at": "2023-11-14T22:13:20.123Z",
  "error": true,
  "phones": 3
}"#;

    const ROW_NONE: &str = r#"{
  "vendor": "snom",
  "model": "D785",
  "mode": "replace",
  "updated_at": null,
  "error": false,
  "phones": 0
}"#;

    const FAILURE_FULL: &str = r#"{
  "at": "2023-11-14T22:13:20Z",
  "mac": "80:5e:c0:aa:16:01",
  "message": "riga 3: variabile sconosciuta"
}"#;

    const FAILURE_NONE: &str = r#"{
  "at": null,
  "mac": "80:5e:c0:aa:16:01",
  "message": "errore"
}"#;

    const VIEW_FULL: &str = r#"{
  "vendor": "yealink",
  "model": "T54W",
  "mode": "extra",
  "source": "account.1.label = {{ line.label }}",
  "updated_at": "2023-11-14T22:13:20.123Z",
  "last_error": {
    "at": "2023-11-14T22:13:20Z",
    "mac": "80:5e:c0:aa:16:01",
    "message": "riga 3: variabile sconosciuta"
  }
}"#;

    const VIEW_NONE: &str = r#"{
  "vendor": "gigaset",
  "model": "N670",
  "mode": "replace",
  "source": "",
  "updated_at": null,
  "last_error": null
}"#;

    const PREVIEW: &str = r#"{
  "text": "account.1.password = ********",
  "errors": [
    {
      "line": 4,
      "message": "filtro sconosciuto"
    },
    {
      "line": null,
      "message": "uscita troppo lunga"
    }
  ],
  "warnings": [
    "Fanvil e Poly"
  ]
}"#;

    const PREVIEW_EMPTY: &str = r#"{
  "text": "",
  "errors": [],
  "warnings": []
}"#;

    const FIRMWARE_FULL: &str = r#"{
  "vendor": "yealink",
  "model": "T54W",
  "platform_default": "96.86.0.10",
  "choice": {
    "type": "version",
    "version": "96.86.0.20"
  },
  "effective": "96.86.0.20",
  "source": "tenant",
  "warning": {
    "type": "firmware_mancante",
    "version": "96.86.0.20"
  },
  "available": [
    "96.86.0.10",
    "96.86.0.20"
  ],
  "phones": 4,
  "outdated": 1
}"#;

    const FIRMWARE_PLATFORM: &str = r#"{
  "vendor": "snom",
  "model": "D785",
  "platform_default": null,
  "choice": {
    "type": "platform"
  },
  "effective": null,
  "source": "none",
  "warning": null,
  "available": [],
  "phones": 0,
  "outdated": 0
}"#;

    const FIRMWARE_OFF: &str = r#"{
  "vendor": "snom",
  "model": "D785",
  "platform_default": null,
  "choice": {
    "type": "off"
  },
  "effective": null,
  "source": "off",
  "warning": null,
  "available": [],
  "phones": 0,
  "outdated": 0
}"#;

    use super::w3::{MILLIS, OUT_OF_RANGE, WHOLE, at, check, pretty};
    use yggdrasil_server::services::phones::{
        FileTemplateRow, FileTemplateView, FirmwareChoiceInput, FirmwareRow, TemplateFailureView,
        TemplatePreview,
    };
    use yggdrasil_telephony::provisioning::custom::{TemplateError, TemplateMode};
    use yggdrasil_telephony::provisioning::{FirmwareSource, FirmwareWarning, Vendor};

    fn row_full() -> FileTemplateRow {
        FileTemplateRow {
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            mode: TemplateMode::Extra,
            updated_at: at(MILLIS),
            error: true,
            phones: 3,
        }
    }

    fn row_none() -> FileTemplateRow {
        FileTemplateRow {
            vendor: Vendor::Snom,
            model: "D785".into(),
            mode: TemplateMode::Replace,
            updated_at: None,
            error: false,
            phones: 0,
        }
    }

    fn failure_full() -> TemplateFailureView {
        TemplateFailureView {
            at: at(WHOLE),
            mac: "80:5e:c0:aa:16:01".into(),
            message: "riga 3: variabile sconosciuta".into(),
        }
    }

    fn failure_none() -> TemplateFailureView {
        TemplateFailureView {
            at: at(OUT_OF_RANGE),
            mac: "80:5e:c0:aa:16:01".into(),
            message: "errore".into(),
        }
    }

    fn view_full() -> FileTemplateView {
        FileTemplateView {
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            mode: TemplateMode::Extra,
            source: "account.1.label = {{ line.label }}".into(),
            updated_at: at(MILLIS),
            last_error: Some(failure_full()),
        }
    }

    fn view_none() -> FileTemplateView {
        FileTemplateView {
            vendor: Vendor::Gigaset,
            model: "N670".into(),
            mode: TemplateMode::Replace,
            source: String::new(),
            updated_at: None,
            last_error: None,
        }
    }

    fn preview() -> TemplatePreview {
        TemplatePreview {
            text: "account.1.password = ********".into(),
            errors: vec![
                TemplateError {
                    line: Some(4),
                    message: "filtro sconosciuto".into(),
                },
                TemplateError {
                    line: None,
                    message: "uscita troppo lunga".into(),
                },
            ],
            warnings: vec!["Fanvil e Poly".into()],
        }
    }

    fn preview_empty() -> TemplatePreview {
        TemplatePreview {
            text: String::new(),
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn firmware_full() -> FirmwareRow {
        FirmwareRow {
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            platform_default: Some("96.86.0.10".into()),
            choice: FirmwareChoiceInput::Version {
                version: "96.86.0.20".into(),
            },
            effective: Some("96.86.0.20".into()),
            source: FirmwareSource::Tenant,
            warning: Some(FirmwareWarning::Missing {
                version: "96.86.0.20".into(),
            }),
            available: vec!["96.86.0.10".into(), "96.86.0.20".into()],
            phones: 4,
            outdated: 1,
        }
    }

    fn firmware_platform() -> FirmwareRow {
        FirmwareRow {
            vendor: Vendor::Snom,
            model: "D785".into(),
            platform_default: None,
            choice: FirmwareChoiceInput::Platform,
            effective: None,
            source: FirmwareSource::None,
            warning: None,
            available: Vec::new(),
            phones: 0,
            outdated: 0,
        }
    }

    fn firmware_off() -> FirmwareRow {
        FirmwareRow {
            choice: FirmwareChoiceInput::Off,
            source: FirmwareSource::Off,
            ..firmware_platform()
        }
    }

    #[test]
    fn phone_files_json_unchanged() {
        check(&[
            ("row_full", pretty(&row_full()), ROW_FULL),
            ("row_none", pretty(&row_none()), ROW_NONE),
            ("failure_full", pretty(&failure_full()), FAILURE_FULL),
            ("failure_none", pretty(&failure_none()), FAILURE_NONE),
            ("view_full", pretty(&view_full()), VIEW_FULL),
            ("view_none", pretty(&view_none()), VIEW_NONE),
            ("preview", pretty(&preview()), PREVIEW),
            ("preview_empty", pretty(&preview_empty()), PREVIEW_EMPTY),
            ("firmware_full", pretty(&firmware_full()), FIRMWARE_FULL),
            (
                "firmware_platform",
                pretty(&firmware_platform()),
                FIRMWARE_PLATFORM,
            ),
            ("firmware_off", pretty(&firmware_off()), FIRMWARE_OFF),
        ]);
    }

    /// Il `Debug` della vista con la sorgente non mostra mai la sorgente.
    #[test]
    fn file_template_debug_never_shows_the_source() {
        let text = format!("{:?}", view_full());
        assert!(!text.contains("line.label"), "{text}");
        assert!(text.contains("source_len"), "{text}");
    }
}

mod phone_keys {
    // JSON atteso, scritto sul codice di partenza (96b1b75).
    const MODEL_FULL: &str = r#"{
  "vendor": "yealink",
  "model": "T54W",
  "kind": "desk",
  "lines": 16,
  "keys": 27,
  "line_keys": 27,
  "expansion": {
    "name": "EXP50",
    "keys": 60,
    "max_modules": 3
  }
}"#;

    const MODEL_NONE: &str = r#"{
  "vendor": "gigaset",
  "model": "N670",
  "kind": "dect_base",
  "lines": 20,
  "keys": 0,
  "line_keys": 0,
  "expansion": null
}"#;

    const KEYS_CUSTOM: &str = r#"{
  "mode": "custom",
  "keys": [
    {
      "module": 0,
      "index": 1,
      "kind": {
        "type": "line",
        "line": 1
      },
      "label": "Linea 1"
    },
    {
      "module": 0,
      "index": 2,
      "kind": {
        "type": "blf",
        "extension": "201"
      },
      "label": null
    },
    {
      "module": 0,
      "index": 3,
      "kind": {
        "type": "park",
        "slot": 701
      },
      "label": null
    },
    {
      "module": 0,
      "index": 4,
      "kind": {
        "type": "speed_dial",
        "number": "0612345678"
      },
      "label": "Banca"
    },
    {
      "module": 0,
      "index": 5,
      "kind": {
        "type": "service",
        "code": "hotdesk_login"
      },
      "label": null
    },
    {
      "module": 0,
      "index": 6,
      "kind": {
        "type": "service",
        "code": "dnd"
      },
      "label": null
    },
    {
      "module": 1,
      "index": 7,
      "kind": {
        "type": "directory"
      },
      "label": null
    }
  ],
  "effective": [
    {
      "module": 0,
      "index": 1,
      "action": {
        "type": "line",
        "line": 1
      },
      "label": "Linea 1"
    },
    {
      "module": 0,
      "index": 2,
      "action": {
        "type": "blf",
        "number": "201"
      },
      "label": "Mario"
    },
    {
      "module": 0,
      "index": 3,
      "action": {
        "type": "speed_dial",
        "number": "*11"
      },
      "label": "Accedi postazione"
    },
    {
      "module": 0,
      "index": 4,
      "action": {
        "type": "directory"
      },
      "label": "Rubrica"
    }
  ],
  "warnings": [
    {
      "type": "tasto_orfano",
      "module": 0,
      "index": 2,
      "reason": "interno 201 sparito"
    },
    {
      "type": "linea_senza_interno",
      "index": 1,
      "line": 2
    },
    {
      "type": "modulo_non_montato",
      "module": 2
    },
    {
      "type": "codice_coda_senza_code",
      "index": 9
    }
  ]
}"#;

    const KEYS_INHERIT: &str = r#"{
  "mode": "inherit",
  "keys": [],
  "effective": [],
  "warnings": []
}"#;

    const TEMPLATE_ROW: &str = r#"{
  "vendor": "snom",
  "model": "D785",
  "keys": 7,
  "phones": 2
}"#;

    const TEMPLATE_FULL: &str = r#"{
  "vendor": "yealink",
  "model": "T54W",
  "keys": [
    {
      "module": 0,
      "index": 1,
      "kind": {
        "type": "line",
        "line": 1
      },
      "label": "Linea 1"
    },
    {
      "module": 0,
      "index": 2,
      "kind": {
        "type": "blf",
        "extension": "201"
      },
      "label": null
    },
    {
      "module": 0,
      "index": 3,
      "kind": {
        "type": "park",
        "slot": 701
      },
      "label": null
    },
    {
      "module": 0,
      "index": 4,
      "kind": {
        "type": "speed_dial",
        "number": "0612345678"
      },
      "label": "Banca"
    },
    {
      "module": 0,
      "index": 5,
      "kind": {
        "type": "service",
        "code": "hotdesk_login"
      },
      "label": null
    },
    {
      "module": 0,
      "index": 6,
      "kind": {
        "type": "service",
        "code": "dnd"
      },
      "label": null
    },
    {
      "module": 1,
      "index": 7,
      "kind": {
        "type": "directory"
      },
      "label": null
    }
  ],
  "updated_at": "2023-11-14T22:13:20.123Z"
}"#;

    const TEMPLATE_NONE: &str = r#"{
  "vendor": "yealink",
  "model": "T54W",
  "keys": [],
  "updated_at": null
}"#;

    use super::w3::{MILLIS, check, pretty};
    use yggdrasil_server::services::phones::{
        ExpansionRow, KeysMode, ModelRow, PhoneKeysView, TemplateRow, TemplateView,
    };
    use yggdrasil_telephony::provisioning::{
        DeviceKind, Key, KeyAction, KeyKind, KeyWarning, ResolvedKey, ServiceCode, Vendor,
    };

    fn model_full() -> ModelRow {
        ModelRow {
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            kind: DeviceKind::Desk,
            lines: 16,
            keys: 27,
            line_keys: 27,
            expansion: Some(ExpansionRow {
                name: "EXP50".into(),
                keys: 60,
                max_modules: 3,
            }),
        }
    }

    fn model_none() -> ModelRow {
        ModelRow {
            vendor: Vendor::Gigaset,
            model: "N670".into(),
            kind: DeviceKind::DectBase,
            lines: 20,
            keys: 0,
            line_keys: 0,
            expansion: None,
        }
    }

    fn keys() -> Vec<Key> {
        let key = |index: u16, kind: KeyKind, label: Option<&str>| Key {
            module: u8::from(index > 6),
            index,
            kind,
            label: label.map(str::to_string),
        };
        vec![
            key(1, KeyKind::Line { line: 1 }, Some("Linea 1")),
            key(
                2,
                KeyKind::Blf {
                    extension: "201".into(),
                },
                None,
            ),
            key(3, KeyKind::Park { slot: 701 }, None),
            key(
                4,
                KeyKind::SpeedDial {
                    number: "0612345678".into(),
                },
                Some("Banca"),
            ),
            key(
                5,
                KeyKind::Service {
                    code: ServiceCode::HotdeskLogin,
                },
                None,
            ),
            key(
                6,
                KeyKind::Service {
                    code: ServiceCode::Dnd,
                },
                None,
            ),
            key(7, KeyKind::Directory, None),
        ]
    }

    fn effective() -> Vec<ResolvedKey> {
        let key = |index: u16, action: KeyAction, label: &str| ResolvedKey {
            module: 0,
            index,
            action,
            label: label.into(),
        };
        vec![
            key(1, KeyAction::Line { line: 1 }, "Linea 1"),
            key(
                2,
                KeyAction::Blf {
                    number: "201".into(),
                },
                "Mario",
            ),
            key(
                3,
                KeyAction::SpeedDial {
                    number: "*11".into(),
                },
                "Accedi postazione",
            ),
            key(4, KeyAction::Directory, "Rubrica"),
        ]
    }

    fn warnings() -> Vec<KeyWarning> {
        vec![
            KeyWarning::Orphan {
                module: 0,
                index: 2,
                reason: "interno 201 sparito".into(),
            },
            KeyWarning::LineWithoutExtension { index: 1, line: 2 },
            KeyWarning::ModuleNotMounted { module: 2 },
            KeyWarning::QueueCodeWithoutQueues { index: 9 },
        ]
    }

    fn keys_custom() -> PhoneKeysView {
        PhoneKeysView {
            mode: KeysMode::Custom,
            keys: keys(),
            effective: effective(),
            warnings: warnings(),
        }
    }

    fn keys_inherit() -> PhoneKeysView {
        PhoneKeysView {
            mode: KeysMode::Inherit,
            keys: Vec::new(),
            effective: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn template_row() -> TemplateRow {
        TemplateRow {
            vendor: Vendor::Snom,
            model: "D785".into(),
            keys: 7,
            phones: 2,
        }
    }

    fn template_full() -> TemplateView {
        TemplateView {
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            keys: keys(),
            updated_at: super::w3::at(MILLIS),
        }
    }

    fn template_none() -> TemplateView {
        TemplateView {
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            keys: Vec::new(),
            updated_at: None,
        }
    }

    #[test]
    fn phone_keys_json_unchanged() {
        check(&[
            ("model_full", pretty(&model_full()), MODEL_FULL),
            ("model_none", pretty(&model_none()), MODEL_NONE),
            ("keys_custom", pretty(&keys_custom()), KEYS_CUSTOM),
            ("keys_inherit", pretty(&keys_inherit()), KEYS_INHERIT),
            ("template_row", pretty(&template_row()), TEMPLATE_ROW),
            ("template_full", pretty(&template_full()), TEMPLATE_FULL),
            ("template_none", pretty(&template_none()), TEMPLATE_NONE),
        ]);
    }
}

mod firmware {
    // JSON atteso, scritto sul codice di partenza (96b1b75).
    const ENTRY_FULL: &str = r#"{
  "short_id": "a1b2c3d4",
  "sha256": "abababababababababababababababababababababababababababababababab",
  "vendor": "yealink",
  "models": [
    "T54W",
    "T57W"
  ],
  "version": "96.86.0.20",
  "file_name": "T54W-96.86.0.20.rom",
  "size": 41943040,
  "uploaded_at": "2023-11-14T22:13:20.123Z",
  "note": "correzione BLF",
  "file_present": true,
  "used_by": [
    {
      "type": "platform",
      "model": "yealink/T54W"
    },
    {
      "type": "tenant",
      "slug": "acme",
      "model": "yealink/T57W"
    }
  ]
}"#;

    const ENTRY_NONE: &str = r#"{
  "short_id": "e5f6a7b8",
  "sha256": "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
  "vendor": "snom",
  "models": [
    "D785"
  ],
  "version": "10.1.175.10",
  "file_name": "snomD785-10.1.175.10-r.bin",
  "size": 0,
  "uploaded_at": "2023-11-14T22:13:20Z",
  "note": null,
  "file_present": false,
  "used_by": []
}"#;

    const LIBRARY: &str = r#"{
  "entries": [
    {
      "short_id": "a1b2c3d4",
      "sha256": "abababababababababababababababababababababababababababababababab",
      "vendor": "yealink",
      "models": [
        "T54W",
        "T57W"
      ],
      "version": "96.86.0.20",
      "file_name": "T54W-96.86.0.20.rom",
      "size": 41943040,
      "uploaded_at": "2023-11-14T22:13:20.123Z",
      "note": "correzione BLF",
      "file_present": true,
      "used_by": [
        {
          "type": "platform",
          "model": "yealink/T54W"
        },
        {
          "type": "tenant",
          "slug": "acme",
          "model": "yealink/T57W"
        }
      ]
    },
    {
      "short_id": "e5f6a7b8",
      "sha256": "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      "vendor": "snom",
      "models": [
        "D785"
      ],
      "version": "10.1.175.10",
      "file_name": "snomD785-10.1.175.10-r.bin",
      "size": 0,
      "uploaded_at": "2023-11-14T22:13:20Z",
      "note": null,
      "file_present": false,
      "used_by": []
    }
  ],
  "total_size": 41943040,
  "quota": 2147483648
}"#;

    const TUI_LIBRARY: &str = r#"{
  "entries": [
    {
      "short_id": "a1b2c3d4",
      "sha256": "abababababababababababababababababababababababababababababababab",
      "vendor": "yealink",
      "models": [
        "T54W",
        "T57W"
      ],
      "version": "96.86.0.20",
      "file_name": "T54W-96.86.0.20.rom",
      "size": 41943040,
      "uploaded_at": "2023-11-14T22:13:20.123Z",
      "note": "correzione BLF",
      "file_present": true,
      "used_by": [
        {
          "type": "platform",
          "model": "yealink/T54W"
        },
        {
          "type": "tenant",
          "slug": "acme",
          "model": "yealink/T57W"
        }
      ]
    },
    {
      "short_id": "e5f6a7b8",
      "sha256": "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      "vendor": "snom",
      "models": [
        "D785"
      ],
      "version": "10.1.175.10",
      "file_name": "snomD785-10.1.175.10-r.bin",
      "size": 0,
      "uploaded_at": "2023-11-14T22:13:20Z",
      "note": null,
      "file_present": false,
      "used_by": []
    }
  ],
  "total_size": 41943040,
  "quota": 2147483648,
  "defaults": {
    "snom/D785": "10.1.175.10",
    "yealink/T54W": "96.86.0.20"
  }
}"#;

    const LIBRARY_EMPTY: &str = r#"{
  "entries": [],
  "total_size": 0,
  "quota": 2147483648
}"#;

    use super::w3::{check, pretty};
    use yggdrasil_server::services::firmware::{EntryRow, LibraryView, LibraryWithDefaults};
    use yggdrasil_telephony::provisioning::Vendor;
    use yggdrasil_telephony::provisioning::firmware_store::FirmwareReference;

    fn entry_full() -> EntryRow {
        EntryRow {
            short_id: "a1b2c3d4".into(),
            sha256: "ab".repeat(32),
            vendor: Vendor::Yealink,
            models: vec!["T54W".into(), "T57W".into()],
            version: "96.86.0.20".into(),
            file_name: "T54W-96.86.0.20.rom".into(),
            size: 41_943_040,
            uploaded_at: "2023-11-14T22:13:20.123Z".into(),
            note: Some("correzione BLF".into()),
            file_present: true,
            used_by: vec![
                FirmwareReference::Platform {
                    model: "yealink/T54W".into(),
                },
                FirmwareReference::Tenant {
                    slug: "acme".into(),
                    model: "yealink/T57W".into(),
                },
            ],
        }
    }

    fn entry_none() -> EntryRow {
        EntryRow {
            short_id: "e5f6a7b8".into(),
            sha256: "cd".repeat(32),
            vendor: Vendor::Snom,
            models: vec!["D785".into()],
            version: "10.1.175.10".into(),
            file_name: "snomD785-10.1.175.10-r.bin".into(),
            size: 0,
            uploaded_at: "2023-11-14T22:13:20Z".into(),
            note: None,
            file_present: false,
            used_by: Vec::new(),
        }
    }

    fn library() -> LibraryView {
        LibraryView {
            entries: vec![entry_full(), entry_none()],
            total_size: 41_943_040,
            quota: 2_147_483_648,
        }
    }

    fn library_empty() -> LibraryView {
        LibraryView {
            entries: Vec::new(),
            total_size: 0,
            quota: 2_147_483_648,
        }
    }

    /// Risposta di `FirmwareLibrary` sul canale della TUI: la libreria con
    /// i predefiniti, passata da `serde_json::Value` come fa il canale.
    fn tui_library() -> serde_json::Value {
        let defaults: std::collections::BTreeMap<String, String> = [
            ("snom/D785".to_string(), "10.1.175.10".to_string()),
            ("yealink/T54W".to_string(), "96.86.0.20".to_string()),
        ]
        .into();
        serde_json::to_value(LibraryWithDefaults {
            library: library(),
            defaults,
        })
        .unwrap()
    }

    #[test]
    fn firmware_json_unchanged() {
        check(&[
            ("entry_full", pretty(&entry_full()), ENTRY_FULL),
            ("entry_none", pretty(&entry_none()), ENTRY_NONE),
            ("library", pretty(&library()), LIBRARY),
            ("library_empty", pretty(&library_empty()), LIBRARY_EMPTY),
            ("tui_library", pretty(&tui_library()), TUI_LIBRARY),
        ]);
    }
}

mod provisioning {
    // JSON atteso, scritto sul codice di partenza (96b1b75).
    const PLATFORM_FULL: &str = r#"{
  "public_url": "https://pbx.example.it:8443",
  "sip_host": "sip.example.it",
  "allow_plain_http": true
}"#;

    const PLATFORM_NONE: &str = r#"{
  "public_url": null,
  "sip_host": null,
  "allow_plain_http": false
}"#;

    use super::w3::{check, pretty};
    use yggdrasil_telephony::provisioning::PlatformProvisioning;

    fn platform_full() -> PlatformProvisioning {
        PlatformProvisioning {
            public_url: Some("https://pbx.example.it:8443".into()),
            sip_host: Some("sip.example.it".into()),
            allow_plain_http: true,
        }
    }

    #[test]
    fn provisioning_json_unchanged() {
        check(&[
            ("platform_full", pretty(&platform_full()), PLATFORM_FULL),
            (
                "platform_none",
                pretty(&PlatformProvisioning::default()),
                PLATFORM_NONE,
            ),
        ]);
    }
}

mod voicemail {
    // JSON atteso, scritto sul codice di partenza (0e015a3).
    const BOX_ENABLED: &str = r#"{
  "extension": "101",
  "enabled": true,
  "new": 2,
  "old": 5
}"#;

    const BOX_DISABLED: &str = r#"{
  "extension": "102",
  "enabled": false,
  "new": 0,
  "old": 0
}"#;

    const MESSAGE_FULL: &str = r#"{
  "id": "m1",
  "folder": "inbox",
  "index": 0,
  "caller": "+39 06 •••4321",
  "caller_name": "Mario Rossi",
  "received_ms": 1700000000123,
  "duration_s": 42
}"#;

    const MESSAGE_NONE: &str = r#"{
  "id": "m2",
  "folder": "old",
  "index": 7,
  "caller": null,
  "caller_name": null,
  "received_ms": 0,
  "duration_s": 0
}"#;

    use super::w3::{check, pretty};
    use yggdrasil_server::services::voicemail::{MessageRow, VoicemailBoxRow};
    use yggdrasil_server::voicemail::spool::Folder;

    fn message_full() -> MessageRow {
        MessageRow {
            id: "m1".into(),
            folder: Folder::Inbox,
            index: 0,
            caller: Some("+39 06 •••4321".into()),
            caller_name: Some("Mario Rossi".into()),
            received_ms: 1_700_000_000_123,
            duration_s: 42,
        }
    }

    fn message_none() -> MessageRow {
        MessageRow {
            id: "m2".into(),
            folder: Folder::Old,
            index: 7,
            caller: None,
            caller_name: None,
            received_ms: 0,
            duration_s: 0,
        }
    }

    #[test]
    fn voicemail_json_unchanged() {
        check(&[
            (
                "box_enabled",
                pretty(&VoicemailBoxRow {
                    extension: "101".into(),
                    enabled: true,
                    new: 2,
                    old: 5,
                }),
                BOX_ENABLED,
            ),
            (
                "box_disabled",
                pretty(&VoicemailBoxRow {
                    extension: "102".into(),
                    enabled: false,
                    new: 0,
                    old: 0,
                }),
                BOX_DISABLED,
            ),
            ("message_full", pretty(&message_full()), MESSAGE_FULL),
            ("message_none", pretty(&message_none()), MESSAGE_NONE),
            (
                "folders",
                pretty(&[Folder::Inbox, Folder::Old]),
                "[\n  \"inbox\",\n  \"old\"\n]",
            ),
        ]);
    }
}

mod recordings {
    // JSON atteso, scritto sul codice di partenza (0e015a3).
    const VIEW_QUEUE: &str = r#"{
  "id": "r1",
  "linkedid": "1700000000.1",
  "origin": {
    "kind": "queue",
    "id": "q1",
    "name": "Vendite"
  },
  "started_ms": 1700000000123,
  "ended_ms": 1700000042123,
  "duration_s": 42,
  "size_bytes": 672000,
  "caller": "+39 06 •••4321",
  "called": "500",
  "extensions": [
    "101",
    "102"
  ],
  "missing": false
}"#;

    const VIEW_MISSING: &str = r#"{
  "id": "r2",
  "linkedid": "1700000000.2",
  "origin": {
    "kind": "on_demand",
    "extension": "101"
  },
  "started_ms": 0,
  "ended_ms": 0,
  "duration_s": 0,
  "size_bytes": 0,
  "caller": "",
  "called": "",
  "extensions": [],
  "missing": true
}"#;

    const ORIGINS: &str = r#"[
  {
    "kind": "inbound_route",
    "id": "ir1",
    "name": "Centralino"
  },
  {
    "kind": "outbound_route",
    "id": "or1",
    "name": "Uscita"
  },
  {
    "kind": "queue",
    "id": "q1",
    "name": "Vendite"
  },
  {
    "kind": "extension",
    "number": "101"
  },
  {
    "kind": "on_demand",
    "extension": "102"
  },
  {
    "kind": "conference",
    "id": "c1",
    "name": "Riunione"
  }
]"#;

    const ORIGIN_KINDS: &str = r#"[
  "inbound_route",
  "outbound_route",
  "queue",
  "extension",
  "on_demand",
  "conference"
]"#;

    const PAGE: &str = r#"{
  "recordings": [
    {
      "id": "r1",
      "linkedid": "1700000000.1",
      "origin": {
        "kind": "queue",
        "id": "q1",
        "name": "Vendite"
      },
      "started_ms": 1700000000123,
      "ended_ms": 1700000042123,
      "duration_s": 42,
      "size_bytes": 672000,
      "caller": "+39 06 •••4321",
      "called": "500",
      "extensions": [
        "101",
        "102"
      ],
      "missing": false
    }
  ],
  "has_more": true,
  "used_bytes": 1048576
}"#;

    const PAGE_EMPTY: &str = r#"{
  "recordings": [],
  "has_more": false,
  "used_bytes": 0
}"#;

    const SETTINGS_SOUND: &str = r#"{
  "retention_days": 90,
  "announce_sound": "avviso-registrazione"
}"#;

    const SETTINGS_BEEP: &str = r#"{
  "retention_days": 30,
  "announce_sound": null
}"#;

    /// Risposta di `RecordingsList` sul canale della TUI, passata da
    /// `serde_json::Value` come fa il canale (le chiavi restano nell'ordine
    /// di scrittura: `serde_json` ha `preserve_order` nel workspace).
    const OVERVIEW: &str = r#"{
  "recordings": [
    {
      "id": "r1",
      "linkedid": "1700000000.1",
      "origin": {
        "kind": "queue",
        "id": "q1",
        "name": "Vendite"
      },
      "started_ms": 1700000000123,
      "ended_ms": 1700000042123,
      "duration_s": 42,
      "size_bytes": 672000,
      "caller": "+39 06 •••4321",
      "called": "500",
      "extensions": [
        "101",
        "102"
      ],
      "missing": false
    }
  ],
  "has_more": true,
  "used_bytes": 1048576,
  "retention_days": 90,
  "announce_sound": "avviso-registrazione"
}"#;

    const OVERVIEW_EMPTY: &str = r#"{
  "recordings": [],
  "has_more": false,
  "used_bytes": 0,
  "retention_days": 30,
  "announce_sound": null
}"#;

    use super::w3::{check, pretty};
    use yggdrasil_server::services::recordings::{
        RecordingSettings, RecordingView, RecordingsOverview, RecordingsPage,
    };
    use yggdrasil_telephony::recording::{RecordingOrigin, RecordingOriginKind};

    fn view_queue() -> RecordingView {
        RecordingView {
            id: "r1".into(),
            linkedid: "1700000000.1".into(),
            origin: RecordingOrigin::Queue {
                id: "q1".into(),
                name: "Vendite".into(),
            },
            started_ms: 1_700_000_000_123,
            ended_ms: 1_700_000_042_123,
            duration_s: 42,
            size_bytes: 672_000,
            caller: "+39 06 •••4321".into(),
            called: "500".into(),
            extensions: vec!["101".into(), "102".into()],
            missing: false,
        }
    }

    fn view_missing() -> RecordingView {
        RecordingView {
            id: "r2".into(),
            linkedid: "1700000000.2".into(),
            origin: RecordingOrigin::OnDemand {
                extension: "101".into(),
            },
            started_ms: 0,
            ended_ms: 0,
            duration_s: 0,
            size_bytes: 0,
            caller: String::new(),
            called: String::new(),
            extensions: Vec::new(),
            missing: true,
        }
    }

    fn origins() -> Vec<RecordingOrigin> {
        vec![
            RecordingOrigin::InboundRoute {
                id: "ir1".into(),
                name: "Centralino".into(),
            },
            RecordingOrigin::OutboundRoute {
                id: "or1".into(),
                name: "Uscita".into(),
            },
            RecordingOrigin::Queue {
                id: "q1".into(),
                name: "Vendite".into(),
            },
            RecordingOrigin::Extension {
                number: "101".into(),
            },
            RecordingOrigin::OnDemand {
                extension: "102".into(),
            },
            RecordingOrigin::Conference {
                id: "c1".into(),
                name: "Riunione".into(),
            },
        ]
    }

    fn page() -> RecordingsPage {
        RecordingsPage {
            recordings: vec![view_queue()],
            has_more: true,
            used_bytes: 1_048_576,
        }
    }

    fn page_empty() -> RecordingsPage {
        RecordingsPage {
            recordings: Vec::new(),
            has_more: false,
            used_bytes: 0,
        }
    }

    fn settings_sound() -> RecordingSettings {
        RecordingSettings {
            retention_days: 90,
            announce_sound: Some("avviso-registrazione".into()),
        }
    }

    fn settings_beep() -> RecordingSettings {
        RecordingSettings {
            retention_days: 30,
            announce_sound: None,
        }
    }

    /// La risposta di `RecordingsList` come la compone il canale della TUI
    /// (`tui_channel/recordings.rs`), passata da `serde_json::Value`.
    fn overview(page: RecordingsPage, settings: RecordingSettings) -> serde_json::Value {
        serde_json::to_value(RecordingsOverview::new(page, settings)).unwrap()
    }

    #[test]
    fn recordings_json_unchanged() {
        let kinds = [
            RecordingOriginKind::InboundRoute,
            RecordingOriginKind::OutboundRoute,
            RecordingOriginKind::Queue,
            RecordingOriginKind::Extension,
            RecordingOriginKind::OnDemand,
            RecordingOriginKind::Conference,
        ];
        check(&[
            ("view_queue", pretty(&view_queue()), VIEW_QUEUE),
            ("view_missing", pretty(&view_missing()), VIEW_MISSING),
            ("origins", pretty(&origins()), ORIGINS),
            ("origin_kinds", pretty(&kinds), ORIGIN_KINDS),
            ("page", pretty(&page()), PAGE),
            ("page_empty", pretty(&page_empty()), PAGE_EMPTY),
            ("settings_sound", pretty(&settings_sound()), SETTINGS_SOUND),
            ("settings_beep", pretty(&settings_beep()), SETTINGS_BEEP),
        ]);
    }

    #[test]
    fn recordings_overview_json_unchanged() {
        check(&[
            (
                "overview",
                pretty(&overview(page(), settings_sound())),
                OVERVIEW,
            ),
            (
                "overview_empty",
                pretty(&overview(page_empty(), settings_beep())),
                OVERVIEW_EMPTY,
            ),
        ]);
    }
}

mod conferences {
    // JSON atteso, scritto sul codice di partenza (0e015a3).
    const ROOM_FULL: &str = r#"{
  "name": "Riunione",
  "number": "800",
  "user_pin_set": true,
  "admin_pin_set": true,
  "max_members": 10,
  "wait_for_admin": true,
  "end_on_admin_leave": true,
  "muted_on_join": true,
  "announce_count": false,
  "join_leave_sound": true,
  "music_class": "jazz",
  "trunk_reachable": true,
  "record": true,
  "record_announce_sound": "avviso-sala"
}"#;

    const ROOM_NONE: &str = r#"{
  "name": "Sala",
  "number": "801",
  "user_pin_set": false,
  "admin_pin_set": false,
  "max_members": 50,
  "wait_for_admin": false,
  "end_on_admin_leave": false,
  "muted_on_join": false,
  "announce_count": true,
  "join_leave_sound": false,
  "music_class": null,
  "trunk_reachable": false,
  "record": false,
  "record_announce_sound": null
}"#;

    const LIVE: &str = r#"{
  "number": "800",
  "name": "Riunione",
  "locked": true,
  "participants": [
    {
      "channel": "PJSIP/acme-101-00000001",
      "caller": "101",
      "role": "admin",
      "muted": false,
      "joined_s": 120
    },
    {
      "channel": "PJSIP/acme-trunk-00000002",
      "caller": null,
      "role": "user",
      "muted": true,
      "joined_s": 0
    }
  ]
}"#;

    const LIVE_EMPTY: &str = r#"{
  "number": "801",
  "name": "Sala",
  "locked": false,
  "participants": []
}"#;

    use super::w3::{check, pretty};
    use yggdrasil_server::services::conferences::{ConferenceLive, LiveParticipant};
    use yggdrasil_telephony::conference::{ConferenceRoom, ConferenceRoomView, Role};
    use yggdrasil_telephony::voicemail::Secret;

    fn room_full() -> ConferenceRoom {
        ConferenceRoom {
            user_pin: Some(Secret::new("4711")),
            admin_pin: Some(Secret::new("9876")),
            max_members: 10,
            wait_for_admin: true,
            end_on_admin_leave: true,
            muted_on_join: true,
            announce_count: false,
            join_leave_sound: true,
            music_class: Some("jazz".into()),
            trunk_reachable: true,
            record: true,
            record_announce_sound: Some("avviso-sala".into()),
            ..ConferenceRoom::new("Riunione", "800")
        }
    }

    fn live() -> ConferenceLive {
        ConferenceLive {
            number: "800".into(),
            name: "Riunione".into(),
            locked: true,
            participants: vec![
                LiveParticipant {
                    channel: "PJSIP/acme-101-00000001".into(),
                    caller: Some("101".into()),
                    role: Role::Admin,
                    muted: false,
                    joined_s: 120,
                },
                LiveParticipant {
                    channel: "PJSIP/acme-trunk-00000002".into(),
                    caller: None,
                    role: Role::User,
                    muted: true,
                    joined_s: 0,
                },
            ],
        }
    }

    #[test]
    fn conferences_json_unchanged() {
        let full = pretty(&ConferenceRoomView::from(&room_full()));
        // I PIN non escono mai: solo se ci sono.
        assert!(!full.contains("4711") && !full.contains("9876"), "{full}");
        check(&[
            ("room_full", full, ROOM_FULL),
            (
                "room_none",
                pretty(&ConferenceRoomView::from(&ConferenceRoom::new(
                    "Sala", "801",
                ))),
                ROOM_NONE,
            ),
            ("live", pretty(&live()), LIVE),
            (
                "live_empty",
                pretty(&ConferenceLive {
                    number: "801".into(),
                    name: "Sala".into(),
                    locked: false,
                    participants: Vec::new(),
                }),
                LIVE_EMPTY,
            ),
            (
                "roles",
                pretty(&[Role::Admin, Role::User]),
                "[\n  \"admin\",\n  \"user\"\n]",
            ),
        ]);
    }
}

/// Gemelli UI-server (W6): per ogni coppia da unire, lo stesso dato nella
/// forma del server (quando il server la serializza) e in quella della UI
/// dà lo stesso JSON, scritto qui sul codice di partenza (df6f5e6).
mod ui_twins {
    use super::w3::{check, pretty};
    use yggdrasil_asterisk_supervisor::ReloadOutcome as SupervisorReload;
    use yggdrasil_server::services::classes::ClassInfo;
    use yggdrasil_server::services::contacts::LookupStatsView;
    use yggdrasil_server::services::cti::{CtiConsultationView, CtiPartyView};
    use yggdrasil_server::services::extensions::LinkedUserView;
    use yggdrasil_server::services::queue_agents::{AgentLive, QueueLive};
    use yggdrasil_server::services::security::ImplicitRow;
    use yggdrasil_server::services::settings::SmtpTestView;
    use yggdrasil_server::services::users::UserActionsView;
    use yggdrasil_server::services::voicemail::VoicemailBoxRow;
    use yggdrasil_server::services::webhooks::WebhookNetworkRow;
    use yggdrasil_server::voicemail::spool::Greetings;
    use yggdrasil_telephony::contacts::{LinkableUserView, PersonalExtensionView};
    use yggdrasil_telephony::security::RuleSettings;
    use yggdrasil_telephony::sip_tls::TenantTlsUse;
    use yggdrasil_ui::server as ui;
    use yggdrasil_wire::phone_files::TemplateError;
    use yggdrasil_wire::phones::{DirectoryUrlView, ExtraLine};

    const CLASS: &str = r#"{
  "name": "uscite",
  "description": "Solo nazionali",
  "allowed_routes": [
    "italia",
    "mobili"
  ]
}"#;
    const CLASS_NONE: &str = r#"{
  "name": "vuota",
  "description": null,
  "allowed_routes": []
}"#;
    const AGENT: &str = r#"{
  "extension": "201",
  "logged_in": true,
  "paused": false,
  "in_call": true,
  "static_member": false
}"#;
    const QUEUE_LIVE: &str = r#"{
  "agents": [
    {
      "extension": "201",
      "logged_in": true,
      "paused": false,
      "in_call": true,
      "static_member": false
    }
  ],
  "waiting": 3
}"#;
    const CONSULTATION: &str = r#"{
  "to": "202",
  "answered": false
}"#;
    const PARTY: &str = r#"{
  "kind": "extension",
  "number": "203",
  "name": "Anna"
}"#;
    const PARTY_NONE: &str = r#"{
  "kind": "external",
  "number": null,
  "name": null
}"#;
    const DIRECTORY_URL: &str = r#"{
  "name": "directory.json",
  "url": "https://pbx.example/d/<token>/directory.json"
}"#;
    const EXTRA_LINE: &str = r#"{
  "line": 2,
  "extension": "204"
}"#;
    const IMPLICIT: &str = r#"{
  "network": "10.0.0.0/8",
  "reason": "rete del container"
}"#;
    const LINKABLE: &str = r#"{
  "id": "u1",
  "username": "anna",
  "display_name": "Anna Rossi",
  "extension": "205"
}"#;
    const LINKABLE_NONE: &str = r#"{
  "id": "u2",
  "username": "bruno",
  "display_name": "Bruno",
  "extension": null
}"#;
    const LINKED: &str = r#"{
  "id": "u1",
  "username": "anna",
  "display_name": "Anna Rossi"
}"#;
    const LOOKUP: &str = r#"{
  "active": true,
  "hits": 7,
  "misses": 2,
  "refused": 1,
  "errors": 0,
  "last_hit": "2026-12-15T10:00:00Z"
}"#;
    const LOOKUP_NONE: &str = r#"{
  "active": false,
  "hits": 0,
  "misses": 0,
  "refused": 0,
  "errors": 0,
  "last_hit": null
}"#;
    const PERSONAL_EXTENSION: &str = r#"{
  "number": "206",
  "display_name": "Carla"
}"#;
    const REGENERATION: &str = r#"{
  "at_unix": 1700000000,
  "ok": true,
  "reloaded": false
}"#;
    const RELOAD: &str = r#"{
  "at_unix": 1700000001,
  "ok": false
}"#;
    const RULE: &str = r#"{
  "enabled": true,
  "threshold": 5,
  "window_min": 10
}"#;
    const TLS_USE: &str = r#"{
  "tenant": "acme",
  "extensions": 3,
  "phones": 2,
  "trunks": 1
}"#;
    const SMTP: &str = r#"{
  "sent": false,
  "error": "connessione rifiutata"
}"#;
    const SMTP_SENT: &str = r#"{
  "sent": true,
  "error": null
}"#;
    const TEMPLATE_ERROR: &str = r#"{
  "line": 4,
  "message": "variabile sconosciuta"
}"#;
    const TEMPLATE_ERROR_NONE: &str = r#"{
  "line": null,
  "message": "template vuoto"
}"#;
    const ACTIONS: &str = r#"{
  "edit": true,
  "toggle_active": false,
  "delete": true,
  "reset_password": false,
  "set_roles": true
}"#;
    const BOX: &str = r#"{
  "extension": "101",
  "enabled": true,
  "new": 2,
  "old": 5
}"#;
    const GREETINGS: &str = r#"{
  "unavailable": true,
  "busy": false,
  "name": true
}"#;
    const WEBHOOK_NETWORK: &str = r#"{
  "network": "192.168.1.0/24",
  "tenants": [
    "acme"
  ]
}"#;
    const WEBHOOK_NETWORK_ALL: &str = r#"{
  "network": "10.1.0.0/16",
  "tenants": null
}"#;
    const QUEUE_USAGE: &str = r#"{
  "routes": [
    "entrata"
  ],
  "hidden_routes": 1,
  "apps": [
    "ivr menu"
  ],
  "hidden_apps": 0
}"#;

    fn agent() -> AgentLive {
        AgentLive {
            extension: "201".into(),
            logged_in: true,
            paused: false,
            in_call: true,
            static_member: false,
        }
    }

    fn agent_ui() -> ui::AgentLive {
        ui::AgentLive {
            extension: "201".into(),
            logged_in: true,
            paused: false,
            in_call: true,
            static_member: false,
        }
    }

    /// La vista della UI costruita dai campi del tipo del servizio, come in
    /// `ui_cti::party_view`.
    fn party_ui(party: CtiPartyView) -> ui::CtiPartyView {
        ui::CtiPartyView {
            kind: party.kind,
            number: party.number,
            name: party.name,
        }
    }

    #[test]
    fn ui_twins_json_unchanged() {
        let routes = vec!["italia".to_string(), "mobili".to_string()];
        let party_full = CtiPartyView {
            kind: "extension".into(),
            number: Some("203".into()),
            name: Some("Anna".into()),
        };
        let party_none = CtiPartyView {
            kind: "external".into(),
            number: None,
            name: None,
        };
        // Senza Serialize dal lato server: la forma del server si controlla
        // costruendo la UI dai suoi campi, come fanno le funzioni `ui_*`.
        let consultation = CtiConsultationView {
            to: "202".into(),
            answered: false,
        };
        let regeneration = yggdrasil_server::services::RegenerationOutcome {
            at_unix: 1_700_000_000,
            ok: true,
            reloaded: false,
        };
        let actions = UserActionsView {
            edit: true,
            toggle_active: false,
            delete: true,
            reset_password: false,
            set_roles: true,
        };
        let networks = [
            WebhookNetworkRow {
                network: "192.168.1.0/24".into(),
                tenants: Some(vec!["acme".into()]),
            },
            WebhookNetworkRow {
                network: "10.1.0.0/16".into(),
                tenants: None,
            },
        ];
        check(&[
            (
                "class",
                pretty(&ClassInfo {
                    name: "uscite".into(),
                    description: Some("Solo nazionali".into()),
                    allowed_routes: routes.clone(),
                }),
                CLASS,
            ),
            (
                "class_ui",
                pretty(&ui::ClassInfo {
                    name: "uscite".into(),
                    description: Some("Solo nazionali".into()),
                    allowed_routes: routes,
                }),
                CLASS,
            ),
            (
                "class_none",
                pretty(&ClassInfo {
                    name: "vuota".into(),
                    description: None,
                    allowed_routes: Vec::new(),
                }),
                CLASS_NONE,
            ),
            (
                "class_none_ui",
                pretty(&ui::ClassInfo {
                    name: "vuota".into(),
                    description: None,
                    allowed_routes: Vec::new(),
                }),
                CLASS_NONE,
            ),
            ("agent", pretty(&agent()), AGENT),
            ("agent_ui", pretty(&agent_ui()), AGENT),
            (
                "queue_live",
                pretty(&QueueLive {
                    agents: vec![agent()],
                    waiting: 3,
                }),
                QUEUE_LIVE,
            ),
            (
                "queue_live_ui",
                pretty(&ui::QueueLiveView {
                    agents: vec![agent_ui()],
                    waiting: 3,
                }),
                QUEUE_LIVE,
            ),
            (
                "consultation_ui",
                pretty(&ui::CtiConsultationView {
                    to: consultation.to,
                    answered: consultation.answered,
                }),
                CONSULTATION,
            ),
            ("party_ui", pretty(&party_ui(party_full)), PARTY),
            ("party_none_ui", pretty(&party_ui(party_none)), PARTY_NONE),
            (
                "directory_url",
                pretty(&DirectoryUrlView {
                    name: "directory.json".into(),
                    url: "https://pbx.example/d/<token>/directory.json".into(),
                }),
                DIRECTORY_URL,
            ),
            (
                "directory_url_ui",
                pretty(&ui::DirectoryUrlView {
                    name: "directory.json".into(),
                    url: "https://pbx.example/d/<token>/directory.json".into(),
                }),
                DIRECTORY_URL,
            ),
            (
                "extra_line",
                pretty(&ExtraLine {
                    line: 2,
                    extension: "204".into(),
                }),
                EXTRA_LINE,
            ),
            (
                "extra_line_ui",
                pretty(&ui::ExtraLine {
                    line: 2,
                    extension: "204".into(),
                }),
                EXTRA_LINE,
            ),
            (
                "extra_line_default_ui",
                pretty(&ui::ExtraLine::default()),
                "{\n  \"line\": 0,\n  \"extension\": \"\"\n}",
            ),
            (
                "implicit",
                pretty(&ImplicitRow {
                    network: "10.0.0.0/8".into(),
                    reason: "rete del container".into(),
                }),
                IMPLICIT,
            ),
            (
                "implicit_ui",
                pretty(&ui::ImplicitRow {
                    network: "10.0.0.0/8".into(),
                    reason: "rete del container".into(),
                }),
                IMPLICIT,
            ),
            (
                "linkable",
                pretty(&LinkableUserView {
                    id: "u1".into(),
                    username: "anna".into(),
                    display_name: "Anna Rossi".into(),
                    extension: Some("205".into()),
                }),
                LINKABLE,
            ),
            (
                "linkable_ui",
                pretty(&ui::LinkableUserView {
                    id: "u1".into(),
                    username: "anna".into(),
                    display_name: "Anna Rossi".into(),
                    extension: Some("205".into()),
                }),
                LINKABLE,
            ),
            (
                "linkable_none",
                pretty(&LinkableUserView {
                    id: "u2".into(),
                    username: "bruno".into(),
                    display_name: "Bruno".into(),
                    extension: None,
                }),
                LINKABLE_NONE,
            ),
            (
                "linkable_none_ui",
                pretty(&ui::LinkableUserView {
                    id: "u2".into(),
                    username: "bruno".into(),
                    display_name: "Bruno".into(),
                    extension: None,
                }),
                LINKABLE_NONE,
            ),
            (
                "linked",
                pretty(&LinkedUserView {
                    id: "u1".into(),
                    username: "anna".into(),
                    display_name: "Anna Rossi".into(),
                }),
                LINKED,
            ),
            (
                "linked_ui",
                pretty(&ui::LinkedUserView {
                    id: "u1".into(),
                    username: "anna".into(),
                    display_name: "Anna Rossi".into(),
                }),
                LINKED,
            ),
            (
                "lookup",
                pretty(&LookupStatsView {
                    active: true,
                    hits: 7,
                    misses: 2,
                    refused: 1,
                    errors: 0,
                    last_hit: Some("2026-12-15T10:00:00Z".into()),
                }),
                LOOKUP,
            ),
            (
                "lookup_ui",
                pretty(&ui::LookupStatsView {
                    active: true,
                    hits: 7,
                    misses: 2,
                    refused: 1,
                    errors: 0,
                    last_hit: Some("2026-12-15T10:00:00Z".into()),
                }),
                LOOKUP,
            ),
            (
                "lookup_default",
                pretty(&LookupStatsView::default()),
                LOOKUP_NONE,
            ),
            (
                "lookup_default_ui",
                pretty(&ui::LookupStatsView::default()),
                LOOKUP_NONE,
            ),
            (
                "personal_extension",
                pretty(&PersonalExtensionView {
                    number: "206".into(),
                    display_name: "Carla".into(),
                }),
                PERSONAL_EXTENSION,
            ),
            (
                "personal_extension_ui",
                pretty(&ui::PersonalExtensionView {
                    number: "206".into(),
                    display_name: "Carla".into(),
                }),
                PERSONAL_EXTENSION,
            ),
            (
                "regeneration_ui",
                pretty(&ui::RegenerationOutcome {
                    at_unix: regeneration.at_unix,
                    ok: regeneration.ok,
                    reloaded: regeneration.reloaded,
                }),
                REGENERATION,
            ),
            (
                "reload",
                pretty(&SupervisorReload {
                    at_unix: 1_700_000_001,
                    ok: false,
                }),
                RELOAD,
            ),
            (
                "reload_ui",
                pretty(&ui::ReloadOutcome {
                    at_unix: 1_700_000_001,
                    ok: false,
                }),
                RELOAD,
            ),
            (
                "rule",
                pretty(&RuleSettings {
                    enabled: true,
                    threshold: 5,
                    window_min: 10,
                }),
                RULE,
            ),
            (
                "rule_ui",
                pretty(&ui::RuleSettings {
                    enabled: true,
                    threshold: 5,
                    window_min: 10,
                }),
                RULE,
            ),
            (
                "tls_use",
                pretty(&TenantTlsUse {
                    tenant: "acme".into(),
                    extensions: 3,
                    phones: 2,
                    trunks: 1,
                }),
                TLS_USE,
            ),
            (
                "tls_use_ui",
                pretty(&ui::TenantTlsUse {
                    tenant: "acme".into(),
                    extensions: 3,
                    phones: 2,
                    trunks: 1,
                }),
                TLS_USE,
            ),
            (
                "smtp",
                pretty(&SmtpTestView {
                    sent: false,
                    error: Some("connessione rifiutata".into()),
                }),
                SMTP,
            ),
            (
                "smtp_ui",
                pretty(&ui::SmtpTestView {
                    sent: false,
                    error: Some("connessione rifiutata".into()),
                }),
                SMTP,
            ),
            (
                "smtp_sent",
                pretty(&SmtpTestView {
                    sent: true,
                    error: None,
                }),
                SMTP_SENT,
            ),
            (
                "smtp_sent_ui",
                pretty(&ui::SmtpTestView {
                    sent: true,
                    error: None,
                }),
                SMTP_SENT,
            ),
            (
                "template_error",
                pretty(&TemplateError {
                    line: Some(4),
                    message: "variabile sconosciuta".into(),
                }),
                TEMPLATE_ERROR,
            ),
            (
                "template_error_ui",
                pretty(&ui::TemplateError {
                    line: Some(4),
                    message: "variabile sconosciuta".into(),
                }),
                TEMPLATE_ERROR,
            ),
            (
                "template_error_none",
                pretty(&TemplateError {
                    line: None,
                    message: "template vuoto".into(),
                }),
                TEMPLATE_ERROR_NONE,
            ),
            (
                "template_error_none_ui",
                pretty(&ui::TemplateError {
                    line: None,
                    message: "template vuoto".into(),
                }),
                TEMPLATE_ERROR_NONE,
            ),
            (
                "actions_ui",
                pretty(&ui::UserActionsView {
                    edit: actions.edit,
                    toggle_active: actions.toggle_active,
                    delete: actions.delete,
                    reset_password: actions.reset_password,
                    set_roles: actions.set_roles,
                }),
                ACTIONS,
            ),
            (
                "box",
                pretty(&VoicemailBoxRow {
                    extension: "101".into(),
                    enabled: true,
                    new: 2,
                    old: 5,
                }),
                BOX,
            ),
            (
                "box_ui",
                pretty(&ui::VoicemailBoxRow {
                    extension: "101".into(),
                    enabled: true,
                    new: 2,
                    old: 5,
                }),
                BOX,
            ),
            (
                "greetings",
                pretty(&Greetings {
                    unavailable: true,
                    busy: false,
                    name: true,
                }),
                GREETINGS,
            ),
            (
                "greetings_ui",
                pretty(&ui::Greetings {
                    unavailable: true,
                    busy: false,
                    name: true,
                }),
                GREETINGS,
            ),
            (
                "webhook_networks_ui",
                format!(
                    "{}\n{}",
                    pretty(&ui::WebhookNetworkRow {
                        network: networks[0].network.clone(),
                        tenants: networks[0].tenants.clone(),
                    }),
                    pretty(&ui::WebhookNetworkRow {
                        network: networks[1].network.clone(),
                        tenants: networks[1].tenants.clone(),
                    }),
                ),
                &format!("{WEBHOOK_NETWORK}\n{WEBHOOK_NETWORK_ALL}"),
            ),
            (
                "queue_usage_ui",
                pretty(&ui::QueueUsage {
                    routes: vec!["entrata".into()],
                    hidden_routes: 1,
                    apps: vec!["ivr menu".into()],
                    hidden_apps: 0,
                }),
                QUEUE_USAGE,
            ),
        ]);
    }

    const PREVIEW: &str = r#"{
  "text": "account.1.password = ********",
  "errors": [
    {
      "line": 4,
      "message": "filtro sconosciuto"
    }
  ],
  "warnings": [
    "Fanvil e Poly"
  ]
}"#;

    /// Involucro: l'anteprima del template della UI ha la forma di
    /// `TemplatePreview` del servizio (figli già in `yggdrasil-wire`).
    #[test]
    fn template_preview_json_unchanged() {
        let errors = vec![TemplateError {
            line: Some(4),
            message: "filtro sconosciuto".into(),
        }];
        check(&[
            (
                "preview",
                pretty(&yggdrasil_wire::phone_files::TemplatePreview {
                    text: "account.1.password = ********".into(),
                    errors: errors.clone(),
                    warnings: vec!["Fanvil e Poly".into()],
                }),
                PREVIEW,
            ),
            (
                "preview_ui",
                pretty(&ui::TemplatePreview {
                    text: "account.1.password = ********".into(),
                    errors,
                    warnings: vec!["Fanvil e Poly".into()],
                }),
                PREVIEW,
            ),
            (
                "preview_default_ui",
                pretty(&ui::TemplatePreview::default()),
                "{\n  \"text\": \"\",\n  \"errors\": [],\n  \"warnings\": []\n}",
            ),
        ]);
    }

    /// Le impostazioni di rilevamento della UI senza `prov_scan` (risposta
    /// di un servizio vecchio) prendono la regola predefinita: attiva, 10
    /// eventi in 10 minuti.
    #[test]
    fn detection_without_prov_scan_reads_the_default_rule() {
        let rule = r#"{"enabled":true,"threshold":5,"window_min":10}"#;
        let text = format!(
            r#"{{"sip_password":{rule},"sip_scan":{rule},"web_login":{rule},"ban_base_s":3600,"ban_max_s":604800,"recidive_s":86400}}"#
        );
        let settings: ui::DetectionSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(
            pretty(&settings.prov_scan),
            "{\n  \"enabled\": true,\n  \"threshold\": 10,\n  \"window_min\": 10\n}"
        );
    }
}
