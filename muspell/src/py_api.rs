//! Native della libreria Python (§12.3, P5): `log(level, text)`,
//! `http(json) -> json`, `exec(json) -> json`, `db(json) -> json`, quattro
//! funzioni Rust che chiudono sulla **stessa** [`Api`] di JavaScript
//! (`crate::lib_api`): stessi conteggi (`max_http`, `max_exec`, `max_db`,
//! righe e lunghezza dei `log`), stesso controllo della forma con
//! `deny_unknown_fields`, stessa attesa sincrona della risposta con lo
//! stesso `id`, quindi le stesse cornici.
//!
//! Le native arrivano come tupla alla funzione `install(natives, g)` del
//! prelude congelato, che le chiude nelle funzioni della libreria e non le
//! lascia in nessun modulo. Lo script può raggiungerle per introspezione e
//! chiamarle con testo a piacere: nessuna garanzia dipende dal prelude
//! (§29.3), ogni controllo sta in `Api` e nel server.

use std::cell::RefCell;
use std::rc::Rc;

use rustpython_vm::builtins::PyStrRef;
use rustpython_vm::{PyObjectRef, VirtualMachine};

use crate::api::Api;

/// Tupla `(log, http, exec, db)` delle native per `install`. Ogni testo arriva
/// come `str` (una sottoclasse vale); i surrogati isolati diventano U+FFFD
/// prima di `Api`, che rifiuta comunque ogni JSON fuori forma.
pub fn natives(vm: &VirtualMachine, api: Api) -> PyObjectRef {
    let api = Rc::new(RefCell::new(api));
    let log_api = Rc::clone(&api);
    let log = vm.new_function("log", move |level: PyStrRef, text: PyStrRef| {
        log_api
            .borrow_mut()
            .log(&level.to_string_lossy(), &text.to_string_lossy());
    });
    let http_api = Rc::clone(&api);
    let http = vm.new_function("http", move |request: PyStrRef| -> String {
        http_api.borrow_mut().http(&request.to_string_lossy())
    });
    let exec_api = Rc::clone(&api);
    let exec = vm.new_function("exec", move |request: PyStrRef| -> String {
        exec_api.borrow_mut().exec(&request.to_string_lossy())
    });
    let db = vm.new_function("db", move |request: PyStrRef| -> String {
        api.borrow_mut().db(&request.to_string_lossy())
    });
    vm.ctx
        .new_tuple(vec![log.into(), http.into(), exec.into(), db.into()])
        .into()
}
