//! `yggdrasil-sign`: chiavi e firma dei tarball di rilascio.
//!
//!   yggdrasil-sign gen-key <file-privata> <file-pubblica>
//!   yggdrasil-sign sign    <file-privata> <tarball>
//!   yggdrasil-sign verify  <file-pubblica> <tarball>

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "uso:\n  yggdrasil-sign gen-key <file-privata> <file-pubblica>\n  yggdrasil-sign sign <file-privata> <tarball>\n  yggdrasil-sign verify <file-pubblica> <tarball>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, first, second] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let (first, second) = (Path::new(first), Path::new(second));

    let outcome = match command.as_str() {
        "gen-key" => yggdrasil_tools::generate_key_pair(first, second).map(|public_base64| {
            println!("{public_base64}");
        }),
        "sign" => yggdrasil_tools::sign_tarball(first, second),
        "verify" => yggdrasil_tools::verify_tarball(first, second),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("errore: {error}");
            ExitCode::FAILURE
        }
    }
}
