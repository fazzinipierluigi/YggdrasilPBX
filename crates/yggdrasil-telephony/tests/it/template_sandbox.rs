//! Prova preliminare di `minijinja` 3.1.0 nella sandbox dei file personalizzati
//! (Fase 3, pezzo 3, Task 1). I test registrano con `println!` quello che il
//! documento `docs/progress/tasks/2026-12-05-prova-template-firmware.md` riporta;
//! si eseguono con `--nocapture`. Diventano la base dei test avversari del Task 3.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{self, Write};

use minijinja::value::{Serde, Value, ValueKind};
use minijinja::{Environment, Error, ErrorKind, UndefinedBehavior};

// --- Allocatore che misura il picco di memoria del thread corrente -----------

struct PeakAlloc;

thread_local! {
    static CURRENT: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

fn add(n: usize) {
    let _ = CURRENT.try_with(|c| {
        let v = c.get() + n;
        c.set(v);
        let _ = PEAK.try_with(|p| {
            if v > p.get() {
                p.set(v);
            }
        });
    });
}

fn sub(n: usize) {
    let _ = CURRENT.try_with(|c| c.set(c.get().saturating_sub(n)));
}

// SAFETY: delega a `System`; i contatori sono `Cell` locali al thread, senza
// distruttori e senza allocazioni.
unsafe impl GlobalAlloc for PeakAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        add(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        sub(layout.size());
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        sub(layout.size());
        add(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: PeakAlloc = PeakAlloc;

/// Esegue `f` e torna il picco di memoria allocata dal thread durante `f`,
/// oltre a quella già allocata prima.
fn measure<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let base = CURRENT.with(Cell::get);
    PEAK.with(|p| p.set(base));
    let r = f();
    let peak = PEAK.with(Cell::get);
    (r, peak.saturating_sub(base))
}

// --- Ambiente della sandbox -----------------------------------------------------

// Tarato dal Task 1: con 100 000 il template realistico ne usa il 12,4%.
const FUEL: u64 = 150_000;

#[derive(Clone, Copy)]
enum Format {
    Cfg,
    Xml,
}

fn escape(format: Format, s: &str) -> String {
    let clean: String = s.chars().filter(|c| !c.is_control()).collect();
    match format {
        Format::Cfg => clean,
        Format::Xml => clean
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;"),
    }
}

/// L'ambiente della sandbox come lo prevede la spec §8.1.
fn sandbox(format: Format, fuel: Option<u64>) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_recursion_limit(16);
    env.set_fuel(fuel);
    env.remove_global("debug");
    env.set_formatter(move |out, _state, value| {
        if value.is_safe() {
            out.write_str(value.as_str().unwrap_or_default())?;
            return Ok(());
        }
        if value.is_none() || value.is_undefined() {
            return Ok(());
        }
        // Il `Display` di un booleano è `True`/`False` (stile Python): la spec
        // §8.4 vuole `true`/`false`.
        let text = match value.kind() {
            ValueKind::Bool => value.is_true().to_string(),
            _ => value.to_string(),
        };
        out.write_str(&escape(format, &text))?;
        Ok(())
    });
    env
}

fn ctx() -> Value {
    let base = Value::from(Serde(serde_json::json!({
        "phone": { "mac": "805ec0aa1601", "model": "T57W", "label": "Reception" },
        "lines": [
            { "line": 1, "number": "193", "display_name": "Luca <Verdi> & C.",
              "username": "193", "password": "s3cr3t-sip-pass", "transport": "udp" }
        ],
        "provisioning": { "url": "https://pbx.example/_prov/TOKEN-SEGRETO-0123456789" },
        "firmware": null,
    })));
    // `generated` è sicuro: non passa dall'escape (spec §8.4).
    minijinja::context! {
        generated => Value::from_safe_string("#!version:1.0.0.1\n".into()),
        ..base
    }
}

fn render(env: &Environment<'_>, src: &str) -> Result<String, Error> {
    env.render_str(src, ctx())
}

// --- Test -------------------------------------------------------------------------

#[test]
fn features_compile() {
    let env = sandbox(Format::Cfg, Some(FUEL));
    let out = render(
        &env,
        "{% for l in lines %}{{ loop.index }}:{{ l.number }}{% if loop.nextitem is defined %},{% endif %}{% endfor %}",
    )
    .expect("render");
    assert_eq!(out, "1:193");
    // `adjacent_loop_items`: `loop.previtem`/`loop.nextitem` esistono.
    println!("features_compile: rendering ok = {out:?}");
}

#[test]
fn include_import_extends_are_errors() {
    let env = sandbox(Format::Cfg, Some(FUEL));
    for src in [
        "{% include 'a' %}",
        "{% import 'a' as m %}",
        "{% from 'a' import x %}",
        "{% extends 'a' %}",
        "{% block b %}x{% endblock %}",
        "{% macro m() %}x{% endmacro %}",
        "{% call m() %}x{% endcall %}",
        "{% for x in [1] %}{% break %}{% endfor %}",
    ] {
        let err = env.template_from_str(src).expect_err(src);
        println!(
            "include_import_extends_are_errors: {src:<45} -> {:?} / {}",
            err.kind(),
            err
        );
        assert_eq!(err.kind(), ErrorKind::SyntaxError, "{src}");
    }
}

#[test]
fn no_global_reads_state() {
    let full = Environment::new();
    let globals: Vec<&str> = full.globals().map(|(k, _)| k).collect();
    println!("no_global_reads_state: globali con `builtins` = {globals:?}");
    // `debug()` senza argomenti stampa lo stato, contesto compreso.
    let leak = full
        .render_str("{{ debug() }}", ctx())
        .expect("debug() esiste nelle builtins");
    println!(
        "no_global_reads_state: debug() senza sandbox cita la password = {}",
        leak.contains("s3cr3t-sip-pass")
    );
    assert!(leak.contains("s3cr3t-sip-pass"));

    let env = sandbox(Format::Cfg, Some(FUEL));
    let globals: Vec<&str> = env.globals().map(|(k, _)| k).collect();
    println!("no_global_reads_state: globali nella sandbox = {globals:?}");
    assert!(!globals.contains(&"debug"));
    for src in [
        "{{ debug() }}",
        "{{ self }}",
        "{{ self.x }}",
        "{{ namespace() }}",
        "{{ range(100001)|length }}",
        "{{ range(100000)|length }}",
        "{{ dict(a=1) }}",
        "{{ lines|pprint }}",
        "{{ lines[0]|attr('password') }}",
        "{{ lines[0].password|reverse }}",
        "{{ '%s'|format(lines[0].password) }}",
        "{{ lines[0].items() }}",
        "{{ loop }}",
    ] {
        match render(&env, src) {
            Ok(out) => println!(
                "no_global_reads_state: {src:<40} -> Ok({} byte, password={})",
                out.len(),
                out.contains("s3cr3t-sip-pass")
            ),
            Err(e) => println!(
                "no_global_reads_state: {src:<40} -> Err({:?}: {e})",
                e.kind()
            ),
        }
    }
    let filters = [
        "safe",
        "escape",
        "e",
        "lower",
        "upper",
        "title",
        "capitalize",
        "replace",
        "length",
        "count",
        "dictsort",
        "items",
        "reverse",
        "trim",
        "join",
        "split",
        "lines",
        "default",
        "d",
        "round",
        "abs",
        "int",
        "float",
        "attr",
        "first",
        "last",
        "min",
        "max",
        "sort",
        "list",
        "string",
        "bool",
        "batch",
        "slice",
        "sum",
        "indent",
        "select",
        "reject",
        "selectattr",
        "rejectattr",
        "map",
        "groupby",
        "unique",
        "chain",
        "zip",
        "pprint",
        "format",
        "tojson",
        "urlencode",
    ];
    let mut present = Vec::new();
    let mut absent = Vec::new();
    for f in filters {
        // Un filtro sconosciuto è un errore al rendering, non alla compilazione.
        match render(&env, &format!("{{{{ 1|{f} }}}}")) {
            Err(e) if e.kind() == ErrorKind::UnknownFilter => absent.push(f),
            _ => present.push(f),
        }
    }
    println!("no_global_reads_state: filtri presenti = {present:?}");
    println!("no_global_reads_state: filtri assenti = {absent:?}");
    assert!(absent.contains(&"tojson") && absent.contains(&"urlencode"));
    let tests = [
        "undefined",
        "defined",
        "none",
        "safe",
        "escaped",
        "boolean",
        "odd",
        "even",
        "divisibleby",
        "number",
        "integer",
        "int",
        "float",
        "string",
        "sequence",
        "iterable",
        "mapping",
        "startingwith",
        "endingwith",
        "lower",
        "upper",
        "sameas",
        "eq",
        "ne",
        "lt",
        "le",
        "gt",
        "ge",
        "in",
        "true",
        "false",
        "filter",
        "test",
        "callable",
    ];
    let mut present = Vec::new();
    let mut absent = Vec::new();
    for t in tests {
        match render(&env, &format!("{{{{ 1 is {t} }}}}")) {
            Err(e) if e.kind() == ErrorKind::UnknownTest => absent.push(t),
            _ => present.push(t),
        }
    }
    println!("no_global_reads_state: test presenti = {present:?}");
    println!("no_global_reads_state: test assenti = {absent:?}");
}

#[test]
fn strict_undefined() {
    let env = sandbox(Format::Cfg, Some(FUEL));
    for src in [
        "{{ phone.mca }}",
        "{{ lines[1].number }}",
        "{% if phone.nope %}x{% endif %}",
        "{{ phone.nope is defined }}",
        "{{ phone.nope|default('d') }}",
        "{{ firmware }}",
    ] {
        match render(&env, src) {
            Ok(out) => println!("strict_undefined: {src:<36} -> Ok({out:?})"),
            Err(e) => println!(
                "strict_undefined: {src:<36} -> Err({:?}, riga {:?}: {e})",
                e.kind(),
                e.line()
            ),
        }
    }
    let err = render(&env, "riga 1\n{{ phone.mca }}").expect_err("strict");
    assert_eq!(err.kind(), ErrorKind::UndefinedError);
    assert_eq!(err.line(), Some(2));
}

#[test]
fn formatter_escapes_unsafe_values_only() {
    let xml = sandbox(Format::Xml, Some(FUEL));
    let out = render(
        &xml,
        "<a>{{ lines[0].display_name }}</a>{{ '<b>'|safe }}{{ generated|safe }}{{ firmware }}{{ 1 }}{{ true }}{{ 'x\ny' }}",
    )
    .expect("render");
    println!("formatter_escapes_unsafe_values_only: xml = {out:?}");
    assert!(out.starts_with("<a>Luca &lt;Verdi&gt; &amp; C.</a><b>#!version"));
    assert!(out.ends_with("1truexy"));
    let cfg = sandbox(Format::Cfg, Some(FUEL));
    let out = render(&cfg, "k = {{ 'a\r\nb.c = 1' }}").expect("render");
    println!("formatter_escapes_unsafe_values_only: cfg = {out:?}");
    assert_eq!(out, "k = ab.c = 1");
    // Una stringa costruita nel template (`~`) non è sicura e passa dall'escape.
    let out = render(&xml, "{{ '<' ~ 'x' }}").expect("render");
    assert_eq!(out, "&lt;x");
}

/// `Write` che si ferma oltre `cap` byte.
struct Capped {
    buf: Vec<u8>,
    cap: usize,
}

impl Write for Capped {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buf.len() + data.len() > self.cap {
            return Err(io::Error::other("file troppo grande"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn capped_writer_stops_output() {
    let env = sandbox(Format::Cfg, None);
    let tmpl = env
        .template_from_str("{% for i in range(100000) %}{{ 'x' * 64 }}\n{% endfor %}")
        .expect("compile");
    let mut w = Capped {
        buf: Vec::new(),
        cap: 1024 * 1024,
    };
    let err = tmpl
        .render_captured_to(ctx(), &mut w)
        .map(|_| ())
        .expect_err("cap");
    println!(
        "capped_writer_stops_output: {:?} / {err} / scritti {} byte",
        err.kind(),
        w.buf.len()
    );
    assert_eq!(err.kind(), ErrorKind::WriteFailure);
    assert!(w.buf.len() <= 1024 * 1024);
}

#[test]
fn fuel_stops_nested_loops() {
    let env = sandbox(Format::Cfg, Some(FUEL));
    for src in [
        "{% for i in range(100000) %}{% for j in range(100000) %}{% endfor %}{% endfor %}",
        "{% for i in range(100000) %}x{% endfor %}",
        "{{ 'x' * 100000000 }}",
        "{% for i in range(1000) %}{% for j in range(1000) %}{{ i }}{% endfor %}{% endfor %}",
    ] {
        let start = std::time::Instant::now();
        let err = render(&env, src).expect_err(src);
        println!(
            "fuel_stops_nested_loops: {src:<80} -> {:?} in {:?}",
            err.kind(),
            start.elapsed()
        );
        assert!(matches!(
            err.kind(),
            ErrorKind::OutOfFuel | ErrorKind::InvalidOperation
        ));
    }
}

#[test]
fn doubling_memory_is_measured() {
    let doubling = |n: usize| {
        let mut s = String::from("{% set a = 'xxxxxxxxxxxxxxxx' %}");
        for _ in 0..n {
            s.push_str("{% set a = a ~ a %}");
        }
        s.push_str("{{ a|length }}");
        s
    };
    let env = sandbox(Format::Cfg, Some(FUEL));
    let src = doubling(40);
    let (r, peak) = measure(|| render(&env, &src));
    println!(
        "doubling_memory_is_measured: fuel {FUEL}, 40 raddoppi -> {:?}, picco {} KiB",
        r.as_ref().map_err(|e| e.kind()),
        peak / 1024
    );
    let free = sandbox(Format::Cfg, None);
    for n in [16, 20, 22] {
        let src = doubling(n);
        let (r, peak) = measure(|| render(&free, &src));
        println!(
            "doubling_memory_is_measured: senza fuel, {n} raddoppi -> {:?}, picco {} KiB",
            r.map_err(|e| e.kind()),
            peak / 1024
        );
    }
    for fuel in [10_000u64, 100_000, 150_000, 200_000, 1_000_000] {
        let env = sandbox(Format::Cfg, Some(fuel));
        let src = doubling(40);
        let (r, peak) = measure(|| render(&env, &src));
        println!(
            "doubling_memory_is_measured: fuel {fuel}, 40 raddoppi -> {:?}, picco {} KiB",
            r.map_err(|e| e.kind()),
            peak / 1024
        );
    }
}

#[test]
fn error_messages_and_values() {
    let env = sandbox(Format::Cfg, Some(FUEL));
    for src in [
        "{{ lines[0].password|int }}",
        "{{ lines[0].password|float }}",
        "{{ lines[0].password + 1 }}",
        "{{ lines[0].password[100] }}",
        "{{ provisioning.url|int }}",
        "{{ lines[0].password.nope }}",
        "{{ lines[0].password() }}",
        "{{ lines[0].password|batch('x') }}",
        "{{ range(lines[0].password) }}",
        "{{ lines[0].password is divisibleby 0 }}",
        "{{ 1 / 0 }}",
        "{% for x in lines[0].password %}{{ x|int }}{% endfor %}",
        "{{ lines[0].password|nonexistent }}",
        "{{ lines[0] ~ 1 }}",
        "{{ {lines[0].password: 1}[2] }}",
    ] {
        match render(&env, src) {
            Ok(out) => println!(
                "error_messages_and_values: {src:<56} -> Ok (password nell'uscita = {})",
                out.contains("s3cr3t-sip-pass")
            ),
            Err(e) => {
                let full = format!("{e} {e:?} {e:#}");
                println!(
                    "error_messages_and_values: {src:<56} -> {:?}: {e} [valore citato = {}]",
                    e.kind(),
                    full.contains("s3cr3t") || full.contains("TOKEN-SEGRETO")
                );
            }
        }
    }
}

/// Taratura del `fuel`: un template di circa 300 righe con il ciclo sui tasti di
/// un T57W con tre EXP50 (29 + 3 × 60 = 209 tasti).
#[test]
fn realistic_template_fuel() {
    let mut keys = Vec::new();
    for i in 1..=29 {
        keys.push(serde_json::json!({"module": 0, "index": i, "action": "blf", "value": format!("{}", 100 + i), "label": format!("Interno {}", 100 + i)}));
    }
    for m in 1..=3 {
        for i in 1..=60 {
            keys.push(serde_json::json!({"module": m, "index": i, "action": "speed_dial", "value": format!("0612345{m}{i:02}"), "label": format!("Rapida {m}-{i}")}));
        }
    }
    let ctx = Value::from(Serde(serde_json::json!({
        "phone": {"mac": "805ec0aa1601", "model": "T57W", "label": "Reception"},
        "lines": [{"line": 1, "number": "193", "display_name": "Luca", "username": "193", "password": "p", "transport": "udp"}],
        "sip": {"host": "pbx.example", "port": 5060},
        "settings": {"language": "it", "timezone": "Europe/Rome"},
        "keys": keys,
    })));
    let mut src = String::from("#!version:1.0.0.1\n");
    for i in 0..260 {
        src.push_str(&format!(
            "features.custom_{i} = {{{{ phone.model }}}}-{{{{ sip.host }}}}:{{{{ sip.port }}}}\n"
        ));
    }
    src.push_str(
        "{% for k in keys %}\
{% if k.module == 0 %}linekey.{{ k.index }}.type = {% if k.action == 'blf' %}16{% else %}13{% endif %}\n\
linekey.{{ k.index }}.value = {{ k.value }}\nlinekey.{{ k.index }}.label = {{ k.label|upper }}\n\
{% else %}expansion_module.{{ k.module }}.key.{{ k.index }}.type = 13\n\
expansion_module.{{ k.module }}.key.{{ k.index }}.value = {{ k.value }}\n\
expansion_module.{{ k.module }}.key.{{ k.index }}.label = {{ k.label }}\n{% endif %}{% endfor %}\n",
    );
    for l in 0..30 {
        src.push_str(&format!(
            "account.1.extra_{l} = {{{{ lines[0].number }}}}\n"
        ));
    }
    let env = sandbox(Format::Cfg, Some(FUEL));
    let tmpl = env.template_from_str(&src).expect("compile");
    let mut out = Vec::new();
    let captured = tmpl.render_captured_to(ctx, &mut out).expect("render");
    let (consumed, remaining) = captured.state().fuel_levels().expect("fuel");
    println!(
        "realistic_template_fuel: {} righe di sorgente, {} tasti, uscita {} byte, fuel consumato {consumed}, rimasto {remaining} ({:.1}% di {FUEL})",
        src.lines().count(),
        29 + 180,
        out.len(),
        consumed as f64 * 100.0 / FUEL as f64
    );
    assert!(consumed < FUEL / 10, "fuel {consumed}");
}
