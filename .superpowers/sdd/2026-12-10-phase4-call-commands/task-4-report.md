# Task 4 — report

Fatto: `AppOriginate` con `other_channel_id` e `formats`; `AriClient::user_event`; metodo `user_event` in `ServicesAri` (impl per `AriClient`, finti `FakeAri` e `CallsFake`); paging con `None`/`None`.

Test (in `crates/yggdrasil-ari/tests/it/bridges.rs`, dove stanno gli originate): `originate_other_channel_id`, `originate_formats`, `user_event_request`, `user_event_missing_source_is_an_error` (422).
Esiti: ari `channels bridges` 26/26; server `call_services calls_app paging` 144/144; fmt e clippy puliti.

Originate/create verso un `Local` senza `formats` oggi:
- `crates/yggdrasil-server/src/calls/session.rs:93-101` `leg_request` (gamba `sys_dleg`, `AppCreate` via `channels/create`, nessun campo `formats` in `AppCreate`).
- `crates/yggdrasil-ari/src/astdb.rs:578-580` `Local/answer@{context}` via `AriClient::originate` (richieste astdb, senza formats).
- Paging (`crates/yggdrasil-server/src/call_services/paging.rs:240`) origina verso telefoni PJSIP, non Local.
Nessun altro.
