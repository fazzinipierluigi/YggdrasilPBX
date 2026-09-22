# BLOCKERS

## B1 — Tema OKLCH mancante [RISOLTO 2026-09-22]
Utente ha reincollato il tema, salvato invariato in `style/theme.css`. Nota: `--font-sans`
nel tema fornito è `'Inter', sans-serif`, non "Nunito Sans" come citato nel kickoff §3 —
discrepanza segnalata, valore reale del tema mantenuto senza alterazioni.

### Cronologia (dettaglio originale)
- **Cosa manca**: §3 del kickoff dice che l'utente ha "fornito" un tema OKLCH (font Nunito
  Sans, radius 0.3rem, blocchi `:root`/`.dark` completi) — ma questo tema non è presente nel
  testo ricevuto in questa sessione, probabilmente perché fornito in una sessione precedente
  ora persa.
- **Impatto**: non posso creare `style/theme.css` senza inventare valori OKLCH, il che
  violerebbe esplicitamente la regola "salvare il tema esattamente come fornito, senza
  alterare nessun valore" (§3).
- **Sblocco**: richiesto all'utente di re-incollare il tema (i blocchi CSS `:root` e `.dark`
  completi).
- **Aperto da**: 2026-09-22.
