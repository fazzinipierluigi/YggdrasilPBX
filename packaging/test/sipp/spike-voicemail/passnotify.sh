#!/bin/sh
# Al posto di un comando di yggdrasil: registra in /out/passnotify.log il
# numero e il valore di ogni argomento con cui app_voicemail chiama
# `externpassnotify`, uno per riga, più la riga di comando del processo come
# la vede chiunque legga /proc (ps): è la prova che il PIN vi compare in chiaro.
{
    printf 'argc=%s\n' "$#"
    i=1
    for arg in "$@"; do
        printf 'arg%s=[%s]\n' "$i" "$arg"
        i=$((i + 1))
    done
    printf 'cmdline=[%s]\n' "$(tr '\0' ' ' < /proc/$$/cmdline)"
    printf 'uid=%s\n---\n' "$(id -u)"
} >> /out/passnotify.log
