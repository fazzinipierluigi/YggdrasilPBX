#!/bin/sh
# Al posto del comando `yggdrasil voicemail-pin-changed`: registra in
# /out/passnotify.log il numero e il valore di ogni argomento con cui
# app_voicemail chiama `externpassnotify`, uno per riga.
{
    printf 'argc=%s\n' "$#"
    i=1
    for arg in "$@"; do
        printf 'arg%s=[%s]\n' "$i" "$arg"
        i=$((i + 1))
    done
    printf 'uid=%s\n---\n' "$(id -u)"
} >> /out/passnotify.log
