//! Il comando da suggerire con `sudo`: lo stesso con cui la TUI è stata
//! lanciata (`argv[0]` così com'è, più gli argomenti originali), perché il
//! binario installato non è nel `PATH`.

/// Comando suggerito quando `argv` è vuoto.
const FALLBACK: &str = "sudo yggdrasil tui";

/// Argomento pronto per una shell POSIX: com'è se contiene solo caratteri
/// sicuri, altrimenti fra apici singoli.
pub fn shell_quote(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:=@%+,".contains(c));
    if safe {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// `sudo` seguito da `argv` (programma e argomenti originali), con gli
/// argomenti quotati per la shell.
pub fn sudo_command(argv: &[String]) -> String {
    if argv.is_empty() {
        return FALLBACK.to_string();
    }
    let quoted: Vec<String> = argv.iter().map(|arg| shell_quote(arg)).collect();
    format!("sudo {}", quoted.join(" "))
}

/// Testo per l'accesso negato al servizio (socket o `config.toml`).
pub fn denied_text(sudo_command: &str) -> String {
    format!("Serve root o l'utente yggdrasil: {sudo_command}")
}

#[cfg(test)]
mod tests {
    use super::{denied_text, shell_quote, sudo_command};

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_string()).collect()
    }

    #[test]
    fn safe_arguments_stay_as_they_are() {
        for arg in [
            "tui",
            "--config",
            "/etc/yggdrasil/config.toml",
            "a_b-c.d:e=f@g%h+i,j",
        ] {
            assert_eq!(shell_quote(arg), arg);
        }
    }

    #[test]
    fn spaces_metacharacters_and_empty_arguments_are_quoted() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("$HOME;rm -rf *"), "'$HOME;rm -rf *'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote("a\tb"), "'a\tb'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("è"), "'è'");
    }

    #[test]
    fn sudo_command_repeats_the_invocation() {
        assert_eq!(
            sudo_command(&argv(&[
                "/var/lib/yggdrasil/current/yggdrasil",
                "tui",
                "--config",
                "X"
            ])),
            "sudo /var/lib/yggdrasil/current/yggdrasil tui --config X"
        );
        assert_eq!(
            sudo_command(&argv(&["yggdrasil", "tui"])),
            "sudo yggdrasil tui"
        );
        assert_eq!(
            sudo_command(&argv(&["./yggdrasil", "tui", "--raw"])),
            "sudo ./yggdrasil tui --raw"
        );
    }

    #[test]
    fn sudo_command_quotes_program_and_arguments() {
        assert_eq!(
            sudo_command(&argv(&[
                "/opt/my dir/yggdrasil",
                "tui",
                "--config",
                "/etc/a b.toml"
            ])),
            "sudo '/opt/my dir/yggdrasil' tui --config '/etc/a b.toml'"
        );
    }

    #[test]
    fn empty_argv_falls_back_to_the_plain_command() {
        assert_eq!(sudo_command(&[]), "sudo yggdrasil tui");
    }

    #[test]
    fn denied_text_carries_the_command() {
        assert_eq!(
            denied_text("sudo /var/lib/yggdrasil/current/yggdrasil tui"),
            "Serve root o l'utente yggdrasil: sudo /var/lib/yggdrasil/current/yggdrasil tui"
        );
    }
}
