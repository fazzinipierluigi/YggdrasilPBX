#!/bin/sh
# Avvia Asterisk con il loader e le librerie del tarball: nessuna libreria
# del sistema viene usata, glibc compresa. `exec`: il processo resta lo
# stesso (stesso PID, segnali e codice di uscita arrivano direttamente).
# shellcheck disable=SC1007  # `CDPATH=` vuoto è voluto: `cd` non deve stampare né deviare
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P) || exit 127
# Le variabili del loader ereditate farebbero entrare librerie del sistema
# (o cambierebbero il comportamento del loader incluso): si tolgono.
unset LD_LIBRARY_PATH LD_PRELOAD LD_AUDIT LD_ASSUME_KERNEL LD_BIND_NOT \
    LD_BIND_NOW LD_DEBUG LD_DEBUG_OUTPUT LD_DYNAMIC_WEAK LD_HWCAP_MASK \
    LD_ORIGIN_PATH LD_PREFER_MAP_32BIT_EXEC LD_PROFILE LD_PROFILE_OUTPUT \
    LD_SHOW_AUXV LD_TRACE_LOADED_OBJECTS LD_USE_LOAD_BIAS LD_VERBOSE LD_WARN
# Oltre all'elenco noto (che non dipende da comandi esterni), ogni altra
# variabile LD_* presente. I nomi passano dal filtro di `sed`: solo lettere,
# cifre e `_`, mai eseguiti come codice.
for ld_name in $(env | sed -n 's/^\(LD_[A-Za-z0-9_]*\)=.*/\1/p'); do
    unset "$ld_name"
done
unset ld_name
# Moduli gconv (conversioni di `iconv`): la glibc inclusa li cercherebbe in un
# percorso assoluto del sistema. GCONV_PATH è l'unica variabile che il wrapper
# aggiunge; la ereditano anche i processi figli di Asterisk.
GCONV_PATH="$here/lib/gconv"
export GCONV_PATH
# `--inhibit-cache`: /etc/ld.so.cache elenca le librerie del sistema, il
# loader incluso non deve consultarla (vale anche per i `dlopen` successivi).
# `--argv0` è il percorso di questo wrapper: per riavviarsi (`core restart`)
# Asterisk riesegue il proprio argv[0], e deve ripassare da qui.
exec "$here/lib/ld-linux-x86-64.so.2" --inhibit-cache --library-path "$here/lib" --argv0 "$here/asterisk" "$here/asterisk.bin" "$@"
