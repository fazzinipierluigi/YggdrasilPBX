# DECISIONS (ADR)

## ADR-0003 — Multi-tenancy MongoDB

- **Stato**: Decisa e confermata dall'utente. Non in discussione, solo documentata.
- **Decisione**: pattern database-per-tenant. Un database di controllo `yggdrasil_control`
  (tenant, utenti globali, licenze, versioni) più un database `tenant_{slug}` per ciascun
  tenant (configurazioni, CDR, log, agenti, credenziali, tutto il resto).
- **Motivazione**: elimina strutturalmente la classe di bug da "tenant leak" della versione
  PHP precedente (singolo DB + `tenant_id`), dove ogni query doveva ricordarsi il filtro.
- **Conseguenze**:
  - Connection pool per tenant (o gestione dinamica delle connessioni Mongo per database).
  - Provisioning di un nuovo tenant = creazione di un nuovo database + set di collezioni.
  - Migrazioni di schema vanno applicate per-tenant, non una volta sola.
- **Da definire in Fase 0** (dettagli di implementazione, non la scelta del pattern):
  - Uso di collezioni time-series MongoDB per il CDR.
  - Se il vector search per le Knowledge Base degli agenti richieda MongoDB Atlas o sia
    disponibile in modo sufficiente su MongoDB Community self-hosted (da verificare, non
    assumere Atlas come target di deploy).

## ADR-0001 — Build e distribuzione di Asterisk

- **Stato**: proposta in preparazione, da validare con l'utente. Vedi presentazione in chat.

## ADR-0002 — Sandboxing multi-linguaggio senza container

- **Stato**: proposta in preparazione, da validare con l'utente. Vedi presentazione in chat.

## ADR-0004 — Self-update sicuro

- **Stato**: proposta in preparazione, da validare con l'utente. Vedi presentazione in chat.
