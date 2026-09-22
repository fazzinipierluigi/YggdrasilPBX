# JOURNAL

## 2026-09-22 — Sessione 1: kickoff Rust edition
- Ricevuto kickoff prompt completo (pivot da PHP/Laravel a Rust/Axum/Leptos/MongoDB).
- Prima sessione confermata (directory vuota, nessun git).
- git init, branch `master` + `develop` creati (§13).
- Scaffolding workspace Cargo: 15 crate lib + `yggdrasil-server` (bin) + `muspell` (bin
  separato), tutti stub (§4.2).
- `asterisk-build/` placeholder, `.github/workflows/release.yml` scaffold non funzionante
  (§8.1), `docs/progress/` creata (§12).
- Bloccato su `style/theme.css`: il tema OKLCH (§3) non è presente in questa sessione,
  richiesto all'utente — vedi BLOCKERS.md.
- Avviata ricerca per le proposte ADR-0001, ADR-0002, ADR-0004 e ricostruzione catalogo
  funzionale (§7), da presentare per validazione prima di procedere con codice applicativo.
- Utente ha fornito il tema OKLCH reale (blocker B1 risolto): salvato invariato in
  `style/theme.css`. Nota: font-sans reale è Inter, non Nunito Sans come citato nel kickoff.
- Ricerca completata per tutte e tre le ADR + catalogo funzionale (docs/feature-catalog.md,
  159 righe, 11 macro-aree + sezione feature nuove). Proposte scritte in DECISIONS.md,
  stato PROPOSTA in attesa di validazione utente. Sessione ferma qui per §17 punto 7.
- Utente ha validato con 4 correzioni: nessun supporto macOS (in nessuna forma, corregge
  §2 kickoff), tag SEMVER senza prefisso `v` (corregge §8.1), repo pubblico, licenza MIT.
  Applicate: `LICENSE` (MIT), `Cargo.toml` workspace.package.license = "MIT",
  `.github/workflows/release.yml` aggiornato (tag senza `v`, matrice solo linux-x86_64,
  rimosso job macos), ADR-0001/0002/0004 marcate DECISA in DECISIONS.md. Pronta a
  iniziare Fase 0 reale (RBAC, Mongo, asterisk-supervisor).

## 2026-09-23 — Sessione 2: yggdrasil-db completato
- Implementati tutti gli 8 task del piano `docs/superpowers/plans/2026-09-22-yggdrasil-db.md`
  via subagent-driven-development:
  - Task 1-7: DbError, TenantSlug, MongoContext, migration engine, tenant registry
    (provision_tenant + read), tenant isolation test (revisati e approvati precedentemente).
  - Task 8 (Rifinitura API pubblica): doc comment a livello di crate, verifica finale.
- Completate verifiche finali: 29 test passati (15 unit + 14 integrazione), `cargo fmt --check` OK,
  `cargo clippy` -D warnings OK, `cargo build --workspace` OK.
- `crates/yggdrasil-db/src/lib.rs` aggiornato con doc comment e re-export list stabilizzato.
- Aggiornati `docs/progress/STATE.md` e `docs/progress/JOURNAL.md` per riflettere completamento.
- Prossimo: yggdrasil-acl (RBAC backend) dipende da questo crate.
