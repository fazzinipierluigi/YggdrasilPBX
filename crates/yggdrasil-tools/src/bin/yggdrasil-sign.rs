//! `yggdrasil-sign`: chiavi e firma dei tarball di rilascio.
//!
//!   yggdrasil-sign gen-key <file-privata> <file-pubblica>
//!   yggdrasil-sign sign    <file-privata> <tarball>
//!   yggdrasil-sign verify  <file-pubblica> <tarball>
//!   yggdrasil-sign public-key <file-privata>

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "uso:\n  yggdrasil-sign gen-key <file-privata> <file-pubblica>\n  yggdrasil-sign sign <file-privata> <tarball>\n  yggdrasil-sign verify <file-pubblica> <tarball>\n  yggdrasil-sign public-key <file-privata>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.as_slice() {
        [command, private] if command == "public-key" => {
            yggdrasil_tools::public_key_base64(Path::new(private)).map(|public_base64| {
                println!("{public_base64}");
            })
        }
        [command, first, second] => {
            let (first, second) = (Path::new(first), Path::new(second));
            match command.as_str() {
                "gen-key" => {
                    yggdrasil_tools::generate_key_pair(first, second).map(|public_base64| {
                        println!("{public_base64}");
                    })
                }
                "sign" => yggdrasil_tools::sign_tarball(first, second),
                "verify" => yggdrasil_tools::verify_tarball(first, second),
                _ => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            }
        }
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
