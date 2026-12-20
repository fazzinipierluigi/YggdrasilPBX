"""Prelude Python di muspell (Fase 5, pezzo 5, §10.2, §11.4, §13.3 della spec).

Importato da Rust dopo Landlock e prima del filtro seccomp, insieme ai moduli
ammessi agli script. `_lockdown` chiude gli import e toglie i builtin e le
funzioni fuori dal filtro (P4); `install` (P5, §12.2, §12.3) mette nei globali
dello script `log`, `http`, `exec`, `db`, `HttpError`, `ExecError`, `DbError`,
chiudendo le native di Rust senza lasciarle in nessun modulo. `db` è la
libreria dei database (Fase 5, pezzo 6, §16 della spec dei database), uguale a
quella di JavaScript.

Non è una barriera (§29.3): per introspezione lo script arriva a `sys`, ai
moduli già caricati e a queste funzioni. Ogni garanzia sta nell'isolamento
(Landlock e seccomp) e in Rust. Dopo ogni modifica rigenerare MANIFEST con
`muspell/pylib/update.sh --manifest`.
"""

import builtins
import math
import sys
import time
from json import dumps as _dumps
from json import loads as _loads
from types import MappingProxyType as _MappingProxy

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


# --- Libreria dello script (§12.2, P5) ---------------------------------------
#
# Solo comodità, come il prelude di JavaScript (`lib_api.rs`): normalizza gli
# argomenti nella forma che Rust si aspetta. I controlli veri sono in Rust
# (forma con `deny_unknown_fields`, conteggi) e nel server (permessi, limiti,
# URL, credenziali, maschera dei segreti).

# Nomi presi ora: lo script può cambiare `builtins` solo per sé.
_str = str
_int = int
_float = float
_bool = bool
_dict = dict
_list = list
_type = type
_isinstance = isinstance
_setattr = object.__setattr__
_tuple = tuple
_isfinite = math.isfinite
_hasattr = hasattr
_getattr = getattr
_len = len
_MAX_FLOAT = sys.float_info.max


class HttpError(Exception):
    """Richiesta HTTP non riuscita; `.code` è il codice del server o di Rust."""

    def __init__(self, code):
        super().__init__("richiesta HTTP non riuscita: " + _str(code))
        self.code = code


class ExecError(Exception):
    """Programma non eseguito; `.code` è il codice del server o di Rust."""

    def __init__(self, code):
        super().__init__("programma non eseguito: " + _str(code))
        self.code = code


class DbError(Exception):
    """Operazione sul database non riuscita (§20.1 della spec dei database).

    `.code` è il codice del server o di Rust; `.sqlstate` e `.index` ci sono
    se il server li dà, altrimenti `None`; `.message` è lo stesso testo di
    `str(e)`, come `e.message` in JavaScript.
    """

    def __init__(self, code, message=None, sqlstate=None, index=None):
        text = "operazione sul database non riuscita: " + _str(code)
        if message is not None:
            text = text + ": " + _str(message)
        super().__init__(text)
        self.code = code
        self.message = text
        self.sqlstate = sqlstate
        self.index = index


def _read_only(self, name, value=None):
    raise AttributeError("oggetto di sola lettura")


class Response:
    """Risposta di `http.request`, di sola lettura."""

    __slots__ = ("status", "headers", "body")
    __setattr__ = _read_only
    __delattr__ = _read_only

    def __init__(self, status, headers, body):
        _setattr(self, "status", status)
        _setattr(self, "headers", headers)
        _setattr(self, "body", body)

    def json(self):
        return _loads(self.body)

    def __repr__(self):
        return "<Response %d>" % self.status


class ExecResult:
    """Esito di `exec.run`, di sola lettura."""

    __slots__ = ("exit", "signal", "stdout", "stderr", "timed_out", "truncated")
    __setattr__ = _read_only
    __delattr__ = _read_only

    def __init__(self, reply):
        for name in ExecResult.__slots__:
            _setattr(self, name, reply[name])

    def __repr__(self):
        return "<ExecResult exit=%r signal=%r>" % (self.exit, self.signal)


# Attributi del risultato di `db` (P7 del piano): ognuno solo se il server
# lo manda.
_DB_FIELDS = (
    "rows",
    "columns",
    "truncated",
    "affected",
    "docs",
    "count",
    "inserted_ids",
    "matched",
    "modified",
    "upserted_id",
    "deleted",
)

# Attributi mostrati da `repr`, come numero (le liste come lunghezza).
_DB_REPR = ("rows", "docs", "affected", "count", "inserted_ids", "matched", "deleted")


class _DbResult:
    """Risultato di un'operazione `db`, di sola lettura; le righe e i
    documenti sono `dict`."""

    __slots__ = _DB_FIELDS
    __setattr__ = _read_only
    __delattr__ = _read_only

    def __init__(self, reply):
        if _isinstance(reply, _dict):
            for name in _DB_FIELDS:
                if name in reply:
                    _setattr(self, name, reply[name])

    def __repr__(self):
        # Mai i valori delle righe: solo quante sono.
        for name in _DB_REPR:
            if _hasattr(self, name):
                value = _getattr(self, name)
                if _isinstance(value, _list):
                    value = _len(value)
                if _type(value) is _int:
                    return "DbResult(%s=%d)" % (name, value)
        return "DbResult()"


def _library(name, **functions):
    """Oggetto di sola lettura con le funzioni date come attributi."""
    attributes = {k: staticmethod(f) for k, f in functions.items()}
    attributes.update(
        __slots__=(),
        __setattr__=_read_only,
        __delattr__=_read_only,
    )
    return _type(name, (), attributes)()


def _is_number(value):
    return _type(value) in (_int, _float) and value >= 0


def _timeout(value):
    """`timeout_ms` come `JSON.stringify` in JavaScript: infinito o oltre
    `f64` diventa `None`, cioè il tempo rimasto (lo taglia comunque Rust)."""
    try:
        value = _float(value)
    except OverflowError:
        return None
    return value if _isfinite(value) else None


def _finite(value):
    """Corpo JSON come `JSON.stringify`: `NaN` e `±Infinity` diventano `None`
    (`null`); le tuple diventano liste come in `json`."""
    if _isinstance(value, _float):
        return value if _isfinite(value) else None
    if _isinstance(value, _dict):
        return {k: _finite(v) for k, v in value.items()}
    if _isinstance(value, (_list, _tuple)):
        return [_finite(v) for v in value]
    return value


def _db_text(value):
    if _type(value) is not _str:
        raise DbError("invalid_request")
    return value


def _db_object(value):
    if not _isinstance(value, _dict):
        raise DbError("invalid_request")
    return value


def _db_params(value):
    if value is None:
        return []
    if not _isinstance(value, (_list, _tuple)):
        raise DbError("invalid_request")
    return _list(value)


def _db_whole(value):
    if value is not None and _type(value) is not _int:
        raise DbError("invalid_request")
    return value


def _db_flag(value):
    if _type(value) is not _bool:
        raise DbError("invalid_request")
    return value


def _db_call(native, name, timeout_ms, req):
    """Una cornice `db` (§15.3 della spec dei database). Solo comodità, come
    `request`: tipi controllati qui, intervalli e forma in Rust, tutto il
    resto nel server. `NaN` e `±Infinity` nei valori diventano `None`, come
    `JSON.stringify`; un `timeout_ms` infinito o oltre `f64` vale il tempo
    rimasto, come in `http`: arriva a Rust come il più grande `float` finito,
    che Rust taglia al tempo rimasto."""
    _db_text(name)
    if timeout_ms is not None:
        if not _is_number(timeout_ms):
            raise DbError("invalid_request")
        timeout_ms = _timeout(timeout_ms)
        if timeout_ms is None:
            timeout_ms = _MAX_FLOAT
    # Le opzioni assenti non vanno nella cornice.
    req = {k: v for k, v in req.items() if v is not None}
    try:
        # `ensure_ascii`: un surrogato isolato arriva a Rust come `\udXXX`,
        # che `serde_json` rifiuta (`invalid_request`).
        request = _dumps(
            {"grant": name, "timeout_ms": timeout_ms, "req": _finite(req)},
            separators=(",", ":"),
            allow_nan=False,
        )
    except (TypeError, ValueError, RecursionError):
        raise DbError("invalid_request") from None
    reply = _loads(native(request))
    err = reply.get("err")
    if err is not None:
        raise DbError(
            err.get("code"), err.get("message"), err.get("sqlstate"), err.get("index")
        )
    return _DbResult(reply.get("ok"))


def install(natives, g):
    """Mette la libreria nei globali `g` dello script (§12.2)."""
    native_log, native_http, native_exec, native_db = natives

    def info(text):
        native_log("info", _str(text))

    def warn(text):
        native_log("warn", _str(text))

    def request(url, *, method="GET", headers=None, body=None, credential=None,
                timeout_ms=None):
        if _type(url) is not _str or _type(method) is not _str:
            raise HttpError("invalid_request")
        pairs = []
        content_type = False
        if headers is not None:
            if not _isinstance(headers, _dict):
                raise HttpError("invalid_request")
            for name, value in _list(headers.items()):
                if _type(name) is not _str or _type(value) is not _str:
                    raise HttpError("invalid_request")
                pairs.append([name, value])
                if name.lower() == "content-type":
                    content_type = True
        if body is not None:
            if _type(body) is _str:
                pass
            elif _isinstance(body, (_dict, _list)):
                try:
                    body = _dumps(
                        _finite(body),
                        separators=(",", ":"),
                        ensure_ascii=False,
                        allow_nan=False,
                    )
                except (TypeError, ValueError, RecursionError):
                    raise HttpError("invalid_request") from None
                if not content_type:
                    pairs.append(["Content-Type", "application/json"])
            else:
                raise HttpError("invalid_request")
        if credential is not None and _type(credential) is not _str:
            raise HttpError("invalid_request")
        if timeout_ms is not None:
            if not _is_number(timeout_ms):
                raise HttpError("invalid_request")
            timeout_ms = _timeout(timeout_ms)
        # `ensure_ascii`: un surrogato isolato arriva a Rust come `\udXXX`,
        # che `serde_json` rifiuta (`invalid_request`).
        reply = _loads(native_http(_dumps({
            "method": method.upper(),
            "url": url,
            "headers": pairs,
            "body": body,
            "credential": credential,
            "timeout_ms": timeout_ms,
        })))
        if reply.get("err") is not None:
            raise HttpError(reply["err"])
        received = {}
        for name, value in reply["headers"]:
            name = name.lower()
            received[name] = received[name] + ", " + value if name in received else value
        return Response(reply["status"], _MappingProxy(received), reply["body"])

    def run(name, args, *, stdin=""):
        if _type(name) is not _str or _type(args) is not _list:
            raise ExecError("args")
        for arg in args:
            if _type(arg) is not _str:
                raise ExecError("args")
        if stdin is not None and _type(stdin) is not _str:
            raise ExecError("args")
        reply = _loads(native_exec(_dumps({
            "name": name,
            "args": _list(args),
            "stdin": stdin if stdin else None,
        })))
        if reply.get("err") is not None:
            raise ExecError(reply["err"])
        return ExecResult(reply)

    # `db` (§16 della spec dei database): il primo argomento è il nome del
    # permesso, le opzioni sono argomenti per nome come in `http.request`.
    def query(name, sql, params=None, *, max_rows=None, timeout_ms=None):
        return _db_call(native_db, name, timeout_ms, {
            "op": "query",
            "sql": _db_text(sql),
            "params": _db_params(params),
            "max_rows": _db_whole(max_rows),
        })

    def execute(name, sql, params=None, *, timeout_ms=None):
        return _db_call(native_db, name, timeout_ms, {
            "op": "execute",
            "sql": _db_text(sql),
            "params": _db_params(params),
        })

    def batch(name, statements, *, timeout_ms=None):
        if not _isinstance(statements, (_list, _tuple)):
            raise DbError("invalid_request")
        listed = []
        for statement in statements:
            statement = _db_object(statement)
            listed.append({
                "sql": _db_text(statement.get("sql")),
                "params": _db_params(statement.get("params")),
            })
        return _db_call(native_db, name, timeout_ms, {
            "op": "batch",
            "statements": listed,
        })

    def find(name, collection, filter, *, projection=None, sort=None, skip=None,
             limit=None, timeout_ms=None):
        return _db_call(native_db, name, timeout_ms, {
            "op": "find",
            "collection": _db_text(collection),
            "filter": _db_object(filter),
            "projection": None if projection is None else _db_object(projection),
            "sort": None if sort is None else _db_object(sort),
            "skip": _db_whole(skip),
            "limit": _db_whole(limit),
        })

    def count(name, collection, filter, *, timeout_ms=None):
        return _db_call(native_db, name, timeout_ms, {
            "op": "count",
            "collection": _db_text(collection),
            "filter": _db_object(filter),
        })

    def insert(name, collection, documents, *, timeout_ms=None):
        if _isinstance(documents, (_list, _tuple)):
            documents = [_db_object(d) for d in documents]
        else:
            documents = [_db_object(documents)]
        return _db_call(native_db, name, timeout_ms, {
            "op": "insert",
            "collection": _db_text(collection),
            "documents": documents,
        })

    def update(name, collection, filter, update, *, many=False, upsert=False,
               timeout_ms=None):
        return _db_call(native_db, name, timeout_ms, {
            "op": "update",
            "collection": _db_text(collection),
            "filter": _db_object(filter),
            "update": _db_object(update),
            "many": _db_flag(many),
            "upsert": _db_flag(upsert),
        })

    def delete(name, collection, filter, *, many=False, timeout_ms=None):
        return _db_call(native_db, name, timeout_ms, {
            "op": "delete",
            "collection": _db_text(collection),
            "filter": _db_object(filter),
            "many": _db_flag(many),
        })

    g["log"] = _library("log", info=info, warn=warn)
    g["http"] = _library("http", request=request)
    g["exec"] = _library("exec", run=run)
    g["db"] = _library(
        "db",
        query=query,
        execute=execute,
        batch=batch,
        find=find,
        count=count,
        insert=insert,
        update=update,
        delete=delete,
    )
    g["HttpError"] = HttpError
    g["ExecError"] = ExecError
    g["DbError"] = DbError
