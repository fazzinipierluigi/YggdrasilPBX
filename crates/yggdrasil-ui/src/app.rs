//! Componente radice e documento HTML completo servito dall'SSR.

use crate::layout::HeadCommon;
use crate::pages::backup::BackupPage;
use crate::pages::calls::{PlatformCallsPage, TenantCallsPage};
use crate::pages::cdr::TenantCdrPage;
use crate::pages::classes::{ClassDetailPage, ClassNewPage, ClassesPage};
use crate::pages::conferences::{ConferenceDetailPage, ConferenceNewPage, ConferencesPage};
use crate::pages::contacts::{ContactDetailPage, ContactNewPage, ContactsPage};
use crate::pages::errors::NotFound;
use crate::pages::extensions::{ExtensionDetailPage, ExtensionNewPage, ExtensionsPage};
use crate::pages::firmware::FirmwarePage;
use crate::pages::inbound_routes::{
    InboundRouteDetailPage, InboundRouteNewPage, InboundRoutesPage,
};
use crate::pages::ivrs::{IvrDetailPage, IvrNewPage, IvrsPage};
use crate::pages::login::{PlatformLoginPage, TenantLoginPage};
use crate::pages::outbound_routes::{
    OutboundRouteDetailPage, OutboundRouteNewPage, OutboundRoutesPage,
};
use crate::pages::paging::{PagingDetailPage, PagingNewPage, PagingPage};
use crate::pages::parking::{ParkingDetailPage, ParkingNewPage, ParkingPage};
use crate::pages::personal_contacts::{
    PersonalContactDetailPage, PersonalContactNewPage, PersonalContactsPage,
};
use crate::pages::phone_files::FileEditorPage;
use crate::pages::phone_keys::KeyTemplatePage;
use crate::pages::phones::{PhoneDetailPage, PhoneNewPage, PhonesPage};
use crate::pages::platform_trunks::PlatformTrunksPage;
use crate::pages::provisioning::ProvisioningPage;
use crate::pages::queues::{QueueDetailPage, QueueNewPage, QueuesPage};
use crate::pages::recordings::RecordingsPage;
use crate::pages::ring_groups::{RingGroupDetailPage, RingGroupNewPage, RingGroupsPage};
use crate::pages::schedules::{ScheduleDetailPage, ScheduleNewPage, SchedulesPage};
use crate::pages::security::SecurityPage;
use crate::pages::settings::TenantSettingsPage;
use crate::pages::setup::SetupPage;
use crate::pages::sip_tls::SipTlsPage;
use crate::pages::sounds::{SoundDetailPage, SoundNewPage, SoundsPage};
use crate::pages::trunks::{TrunkDetailPage, TrunkNewPage, TrunksPage};
use crate::pages::voicemail::{VoicemailBoxPage, VoicemailPage};
use crate::pages::{PlatformDashboard, TenantDashboard};
use leptos::prelude::*;
use leptos_meta::{MetaTags, Title, provide_meta_context};
use leptos_router::SsrMode;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

/// Documento HTML completo per l'SSR: `<head>` comune ([`HeadCommon`]: CSS
/// del sito e script del tema), script di idratazione e meta di
/// `leptos_meta`; `<body>` con [`App`].
///
/// Il `Router` lato server legge l'URL della richiesta dal contesto
/// (`RequestUrl`), fornito da `leptos_axum` per ogni richiesta servita da
/// `yggdrasil_server::ui::router`; chi renderizza la shell fuori da lì (i
/// test) deve fornirlo.
pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="it">
            <head>
                <HeadCommon />
                <AutoReload options=options.clone() />
                <HydrationScripts options />
                <MetaTags />
            </head>
            <body>
                <App />
            </body>
        </html>
    }
}

/// Componente radice: meta della pagina e instradamento.
///
/// Ogni percorso ha una voce in `yggdrasil_server::ui_auth::UI_PAGES` con il
/// suo accesso (pubblico, sessione di piattaforma o permesso del tenant): un
/// test del server fallisce se ne manca una. Le pagine di piattaforma
/// precedono quelle con `:tenant`, così `/platform/` non è letto come un
/// tenant (lo slug `platform` è comunque riservato). `/setup` è il wizard di
/// primo avvio, servito solo in modalità setup.
///
/// Pagine di gestione sotto `/{t}/admin/...` e `/platform/admin/...`
/// (`admin` non è uno slug ammesso come secondo segmento di nessuna API
/// REST). `new` precede `:number`/`:name`: la prima rotta che corrisponde
/// vince, quindi un elemento chiamato `new` non avrebbe la pagina di
/// dettaglio (per trunk e rotte il dominio rifiuta il nome `new`).
///
/// Le pagine di gestione si renderizzano in modalità `Async`: il server
/// aspetta i dati e manda l'HTML completo, senza frammenti sostituiti dal
/// client. Dialoghi e moduli stanno così nell'albero renderizzato dal
/// server, l'unico in cui gli id e gli script dei dialoghi del registro
/// rust-ui funzionano.
#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();

    view! {
        <Title text="Yggdrasil PBX" />
        <Router>
            <Routes fallback=NotFound>
                <Route path=path!("/setup") view=SetupPage />
                <Route path=path!("/platform/login") view=PlatformLoginPage />
                <Route path=path!("/platform/") view=PlatformDashboard />
                <Route path=path!("/platform/admin/trunks") view=PlatformTrunksPage ssr=SsrMode::Async />
                <Route path=path!("/platform/admin/script-approvals") view=crate::pages::platform_scripts::PlatformScriptApprovalsPage ssr=SsrMode::Async />
                <Route path=path!("/platform/admin/tenants") view=crate::pages::platform_tenants::PlatformTenantsPage ssr=SsrMode::Async />
                <Route path=path!("/platform/admin/calls") view=PlatformCallsPage ssr=SsrMode::Async />
                <Route path=path!("/platform/admin/security") view=SecurityPage ssr=SsrMode::Async />
                <Route path=path!("/platform/admin/backup") view=BackupPage ssr=SsrMode::Async />
                <Route
                    path=path!("/platform/admin/provisioning")
                    view=ProvisioningPage
                    ssr=SsrMode::Async
                />
                <Route path=path!("/platform/admin/firmware") view=FirmwarePage ssr=SsrMode::Async />
                <Route path=path!("/platform/admin/sip-tls") view=SipTlsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/login") view=TenantLoginPage />
                <Route path=path!("/:tenant/") view=TenantDashboard />
                <Route path=path!("/:tenant/admin/extensions") view=ExtensionsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/extensions/new") view=ExtensionNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/extensions/:number") view=ExtensionDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/contacts") view=ContactsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/contacts/new") view=ContactNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/contacts/:id") view=ContactDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/me/contacts") view=PersonalContactsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/me/tokens") view=crate::pages::personal_tokens::MyTokensPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/me/phone") view=crate::pages::cti::CtiPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/personal-tokens") view=crate::pages::personal_tokens::PersonalTokensPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/users") view=crate::pages::users::UsersPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/roles") view=crate::pages::roles::RolesPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/applications") view=crate::pages::applications::ApplicationsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/applications/:id") view=crate::pages::applications::ApplicationDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/applications/:id/webhooks/:webhook_id") view=crate::pages::webhooks::WebhookDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/vault") view=crate::pages::vault::VaultPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/actuators") view=crate::pages::actuators::ActuatorsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/actuators/:id") view=crate::pages::actuators::ActuatorDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/dynamic-routes") view=crate::pages::dynamic_routes::DynamicRoutesPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/dynamic-routes/:id") view=crate::pages::dynamic_routes::DynamicRouteDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/scripts") view=crate::pages::scripts::ScriptsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/scripts/:id") view=crate::pages::scripts::ScriptDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/password") view=crate::pages::password::PasswordPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/me/contacts/new") view=PersonalContactNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/me/contacts/:id") view=PersonalContactDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/phones") view=PhonesPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/phones/new") view=PhoneNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/phones/:mac") view=PhoneDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/phones/templates/:vendor/:model") view=KeyTemplatePage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/phones/files/:vendor/:model") view=FileEditorPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/queues") view=QueuesPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/queues/new") view=QueueNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/queues/:number") view=QueueDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/sounds") view=SoundsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/sounds/new") view=SoundNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/sounds/:name") view=SoundDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/ivrs") view=IvrsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/ivrs/new") view=IvrNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/ivrs/:name") view=IvrDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/ring-groups") view=RingGroupsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/ring-groups/new") view=RingGroupNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/ring-groups/:name") view=RingGroupDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/parking") view=ParkingPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/parking/new") view=ParkingNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/parking/:name") view=ParkingDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/paging") view=PagingPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/paging/new") view=PagingNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/paging/:name") view=PagingDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/voicemail") view=VoicemailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/voicemail/:number") view=VoicemailBoxPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/conferences") view=ConferencesPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/conferences/new") view=ConferenceNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/conferences/:number") view=ConferenceDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/schedules") view=SchedulesPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/schedules/new") view=ScheduleNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/schedules/:name") view=ScheduleDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/classes") view=ClassesPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/classes/new") view=ClassNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/classes/:name") view=ClassDetailPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/trunks") view=TrunksPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/trunks/new") view=TrunkNewPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/trunks/:name") view=TrunkDetailPage ssr=SsrMode::Async />
                <Route
                    path=path!("/:tenant/admin/outbound-routes")
                    view=OutboundRoutesPage
                    ssr=SsrMode::Async
                />
                <Route
                    path=path!("/:tenant/admin/outbound-routes/new")
                    view=OutboundRouteNewPage
                    ssr=SsrMode::Async
                />
                <Route
                    path=path!("/:tenant/admin/outbound-routes/:name")
                    view=OutboundRouteDetailPage
                    ssr=SsrMode::Async
                />
                <Route
                    path=path!("/:tenant/admin/inbound-routes")
                    view=InboundRoutesPage
                    ssr=SsrMode::Async
                />
                <Route
                    path=path!("/:tenant/admin/inbound-routes/new")
                    view=InboundRouteNewPage
                    ssr=SsrMode::Async
                />
                <Route
                    path=path!("/:tenant/admin/inbound-routes/:name")
                    view=InboundRouteDetailPage
                    ssr=SsrMode::Async
                />
                <Route path=path!("/:tenant/admin/calls") view=TenantCallsPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/cdr") view=TenantCdrPage ssr=SsrMode::Async />
                <Route path=path!("/:tenant/admin/recordings") view=RecordingsPage ssr=SsrMode::Async />
                <Route
                    path=path!("/:tenant/admin/settings")
                    view=TenantSettingsPage
                    ssr=SsrMode::Async
                />
            </Routes>
        </Router>
    }
}
