//! `yggdrasil-ari-ping`: interroga ARI con il client reale del supervisor
//! (`AriClient::ping`). Serve allo smoke test della build: prova che la
//! risposta di un Asterisk vero viene letta dal codice che fa l'health check,
//! non solo che il server risponde 200.
//!
//!   yggdrasil-ari-ping --url <base> --username <u> --password <p>
//!
//! `<base>` è l'URL di ARI come lo costruisce il supervisor, per esempio
//! `http://127.0.0.1:8088/ari`. Esce con 0 e stampa la versione di Asterisk
//! se il ping riesce, con 1 su errore, con 2 su uso errato. La password non
//! viene mai stampata.

use std::collections::HashMap;
use std::process::ExitCode;
use yggdrasil_ari::AriClient;

const USAGE: &str =
    "uso: yggdrasil-ari-ping --url <base> --username <utente> --password <password>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 6 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut options: HashMap<&str, &str> = HashMap::new();
    for pair in args.chunks(2) {
        let [name, value] = pair else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        options.insert(name.as_str(), value.as_str());
    }

    let (Some(url), Some(username), Some(password)) = (
        options.get("--url"),
        options.get("--username"),
        options.get("--password"),
    ) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("errore: avvio del runtime fallito: {error}");
            return ExitCode::FAILURE;
        }
    };

    let client = AriClient::new(*url, *username, *password);
    match runtime.block_on(client.ping()) {
        Ok(info) => {
            println!("{}", info.system.version);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("errore: ping di ARI su {url} fallito: {error}");
            ExitCode::FAILURE
        }
    }
}
