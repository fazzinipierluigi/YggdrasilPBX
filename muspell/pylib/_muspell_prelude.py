"""Prelude Python di muspell (Fase 5, pezzo 5, §10.2, §11.4, §13.3 della spec).

Importato da Rust dopo Landlock e prima del filtro seccomp, insieme ai moduli
ammessi agli script. `_lockdown` chiude gli import e toglie i builtin e le
funzioni fuori dal filtro (P4); l'installazione delle native (P5) arriva con il
Task 5.

Non è una barriera (§29.3): per introspezione lo script arriva a `sys`, ai
moduli già caricati e a queste funzioni. Ogni garanzia sta nell'isolamento
(Landlock e seccomp) e in Rust. Dopo ogni modifica rigenerare MANIFEST con
`muspell/pylib/update.sh --manifest`.
"""

import builtins
import sys
import time

# Builtin tolti (§11.4): stdout è il protocollo, niente file né terminale.
_REMOVED_BUILTINS = ("print", "input", "open", "help", "breakpoint", "exit", "quit")

# Funzioni di `time` che chiedono chiamate fuori dal filtro `run` (§6.4):
# `nanosleep`, `clock_getres` (musl non passa dal vDSO), `clock_settime`.
_REMOVED_TIME = (
    "sleep",
    "get_clock_info",
    "clock_getres",
    "clock_settime",
    "clock_settime_ns",
)

# Testo dell'`ImportError` di un modulo non ammesso.
_REFUSED = "modulo non ammesso negli script: "

# Cercatori che restano in `sys.meta_path`: solo moduli integrati e congelati.
_FINDERS = ("BuiltinImporter", "FrozenImporter")


def _warm_up():
    """Prima del filtro: ora locale e fuso (letti una volta, poi in cache)."""
    time.localtime()
    time.mktime(time.localtime())
    time.strftime("%Z %z")
    import datetime

    datetime.datetime.now().astimezone()


def _lockdown(allowed):
    """Chiude gli import e toglie builtin e funzioni (§10.2, punto 8)."""
    allowed = frozenset(allowed)
    _warm_up()

    sys.path.clear()
    sys.path_hooks.clear()
    sys.path_importer_cache.clear()
    sys.meta_path[:] = [
        f for f in sys.meta_path if getattr(f, "__name__", None) in _FINDERS
    ]

    for name in _REMOVED_BUILTINS:
        builtins.__dict__.pop(name, None)
    for name in _REMOVED_TIME:
        if hasattr(time, name):
            delattr(time, name)

    original = builtins.__import__

    def __import__(name, globals=None, locals=None, fromlist=(), level=0):
        # Chi importa è lo script se i suoi globali sono `__main__` o non
        # hanno `__name__` (`eval`/`exec` con un `dict` vuoto, chiamata
        # diretta di `__import__`); i moduli della libreria passano.
        caller = dict.get(globals, "__name__") if type(globals) is dict else None
        if caller is None or caller == "__main__":
            full = "." * level + name if type(name) is str and type(level) is int else name
            if (
                type(name) is not str
                or level != 0
                or name.partition(".")[0] not in allowed
            ):
                raise ImportError(_REFUSED + str(full), name=str(full))
        return original(name, globals, locals, fromlist, level)

    builtins.__import__ = __import__
