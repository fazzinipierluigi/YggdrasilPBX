#!/usr/bin/env python3
"""Validatore dei file della directory per i telefoni (sezione 16v del test).

Uso (dentro un container SIPp, con «run.sh py»):
    directory16v.py <esempio> <file>

<esempio> è un file di /sipp/directory16v/: le copie degli esempi del Task 1
del piano della directory (crates/yggdrasil-telephony/tests/fixtures/
directory/, da tenere uguali). <file> è il corpo scaricato da «run.sh
prov-get» (/work/<nome>.body).

XML: il file deve essere ben formato (come «xmllint --noout»), con la stessa
radice dell'esempio, e ogni elemento del file (percorso dalla radice e nomi
degli attributi) deve esistere nell'esempio: il file può non avere elementi
dell'esempio (un elenco vuoto, nessun «Avanti» sull'ultima pagina), mai
averne di nuovi. JSON: stesse chiavi in cima e nelle voci dell'esempio,
numeri con soli «type» e «dial», tipi e elenchi fra quelli ammessi.

Stampa «struttura ok» e torna 0, altrimenti stampa le differenze e torna 1.
"""

import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

HERE = Path(__file__).resolve().parent / "directory16v"
LISTS = {"interni", "rubrica", "personali"}
KINDS = {"interno", "ufficio", "cellulare", "casa", "fax", "altro"}


def shape(element, prefix=""):
    """Percorsi degli elementi con i nomi dei loro attributi."""
    path = prefix + "/" + element.tag
    out = {(path, tuple(sorted(element.attrib)))}
    for child in element:
        out |= shape(child, path)
    return out


def check_xml(example, served):
    try:
        got = ET.parse(served).getroot()
    except ET.ParseError as error:
        return ["XML non ben formato: %s" % error]
    want = ET.parse(example).getroot()
    if got.tag != want.tag:
        return ["radice %s invece di %s" % (got.tag, want.tag)]
    extra = sorted(shape(got) - shape(want))
    return ["elemento non previsto dall'esempio: %s %s" % item for item in extra]


def check_json(example, served):
    try:
        got = json.load(open(served, encoding="utf-8"))
    except ValueError as error:
        return ["JSON non valido: %s" % error]
    want = json.load(open(example, encoding="utf-8"))
    want.pop("_comment", None)
    problems = []
    if sorted(got) != sorted(want):
        problems.append("chiavi %s invece di %s" % (sorted(got), sorted(want)))
    entry_keys = sorted(want["entries"][0])
    for entry in got.get("entries", []):
        if sorted(entry) != entry_keys:
            problems.append("voce con chiavi %s" % sorted(entry))
            continue
        if entry["list"] not in LISTS:
            problems.append("elenco sconosciuto %s" % entry["list"])
        for number in entry["numbers"]:
            if sorted(number) != ["dial", "type"] or number["type"] not in KINDS:
                problems.append("numero non previsto %s" % number)
            elif not number["dial"].isdigit():
                problems.append("numero da comporre non di sole cifre %s" % number["dial"])
    return problems


def main():
    if len(sys.argv) != 3 or "/" in sys.argv[1]:
        print("uso: directory16v.py <esempio> <file>")
        return 2
    example = HERE / sys.argv[1]
    if example.suffix == ".json":
        problems = check_json(example, sys.argv[2])
    else:
        problems = check_xml(example, sys.argv[2])
    for problem in problems:
        print(problem)
    if problems:
        return 1
    print("struttura ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
