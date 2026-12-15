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
