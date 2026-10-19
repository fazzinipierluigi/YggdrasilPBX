//! Anteprima di una rotta in uscita, calcolata nel browser con la stessa
//! regola del dialplan generato (`yggdrasil_telephony::config_gen`,
//! `outbound_route_context`):
//!
//! ```text
//! exten => {pattern},1,…
//!  same => n,Dial(PJSIP/{prepend}${FILTER(0123456789*#+,${EXTEN:{strip}})}@…)
//! ```
//!
//! cioè: il pattern di Asterisk prende il numero composto; dal numero si
//! tolgono le prime `strip` cifre (`${EXTEN:strip}`), restano solo cifre,
//! `*`, `#` e `+` (`FILTER`) e davanti va il prefisso. La UI la usa per
//! l'anteprima del modulo, per la prova di un numero sull'elenco e per
//! descrivere pattern e trasformazione a parole.

/// Caratteri che `FILTER` lascia passare verso il trunk.
pub const DIAL_FILTER: &str = "0123456789*#+";

/// Massimo di cifre da togliere, come il dominio (`validate_strip`).
pub const MAX_STRIP: u8 = 20;

/// Cifre da togliere dal testo del campo: un intero da 0 a [`MAX_STRIP`],
/// altrimenti `None` (l'anteprima non calcola con un valore che il server
/// rifiuterebbe).
pub fn parse_strip(text: &str) -> Option<u8> {
    text.trim()
        .parse::<u8>()
        .ok()
        .filter(|strip| *strip <= MAX_STRIP)
}

/// Caratteri di un insieme `[…]`, ordinati e senza ripetizioni, scritti
/// per esteso: "1, 3, 4 e 5".
fn set_words(ranges: &[(char, char)]) -> String {
    let mut chars: Vec<char> = ranges.iter().flat_map(|(low, high)| *low..=*high).collect();
    chars.sort_unstable();
    chars.dedup();
    let words: Vec<String> = chars.iter().map(char::to_string).collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} e {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// Elemento di un pattern di Asterisk (dopo `_`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// Un carattere esatto.
    Literal(char),
    /// `X` (0-9), `Z` (1-9), `N` (2-9): il carattere più basso ammesso.
    Digit(char),
    /// `[…]`: cifre singole e intervalli `a-b`.
    Set(Vec<(char, char)>),
    /// `.`: uno o più caratteri qualsiasi (il resto del pattern non conta).
    OneOrMore,
    /// `!`: zero o più caratteri qualsiasi (il resto non conta).
    ZeroOrMore,
}

impl Token {
    fn accepts(&self, c: char) -> bool {
        match self {
            Token::Literal(literal) => *literal == c,
            Token::Digit(lowest) => c.is_ascii_digit() && c >= *lowest && c <= '9',
            Token::Set(ranges) => ranges.iter().any(|(low, high)| c >= *low && c <= *high),
            Token::OneOrMore | Token::ZeroOrMore => true,
        }
    }
}

/// Elementi di un pattern; `None` se il pattern non è ben formato
/// (vuoto, `_` da solo, parentesi non chiusa o vuota). Un numero senza `_`
/// è fatto solo di caratteri esatti. Il trattino fuori dalle parentesi non
/// conta: Asterisk lo ignora (serve solo a leggere meglio, `_3XX-XXXXXXX`).
fn tokens(pattern: &str) -> Option<Vec<Token>> {
    let Some(rest) = pattern.strip_prefix('_') else {
        if pattern.is_empty() {
            return None;
        }
        return Some(pattern.chars().map(Token::Literal).collect());
    };
    if rest.is_empty() {
        return None;
    }
    let mut tokens = Vec::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        let token = match c {
            '-' => continue,
            'X' => Token::Digit('0'),
            'Z' => Token::Digit('1'),
            'N' => Token::Digit('2'),
            '.' => Token::OneOrMore,
            '!' => Token::ZeroOrMore,
            '[' => {
                let mut text = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == ']' {
                        closed = true;
                        break;
                    }
                    text.push(c);
                }
                let ranges = set_ranges(&text);
                if !closed || ranges.is_empty() {
                    return None;
                }
                Token::Set(ranges)
            }
            c => Token::Literal(c),
        };
        tokens.push(token);
    }
    Some(tokens)
}

/// Intervalli di un insieme `[…]`: `2-5` è un intervallo, ogni altro
/// carattere vale per sé.
fn set_ranges(text: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = text.chars().collect();
    let mut ranges = Vec::new();
    let mut index = 0;
    while let Some(&low) = chars.get(index) {
        if chars.get(index + 1) == Some(&'-')
            && let Some(&high) = chars.get(index + 2)
        {
            ranges.push((low.min(high), low.max(high)));
            index += 3;
            continue;
        }
        ranges.push((low, low));
        index += 1;
    }
    ranges
}

/// Il pattern prende il numero composto (regola di Asterisk: `X Z N`, `[…]`,
/// `.` almeno un altro carattere, `!` anche nessuno; senza `_`, il numero
/// esatto).
pub fn pattern_matches(pattern: &str, number: &str) -> bool {
    let Some(tokens) = tokens(pattern) else {
        return false;
    };
    let number: Vec<char> = number.chars().collect();
    let mut position = 0;
    for token in &tokens {
        match token {
            Token::OneOrMore => return number.len() > position,
            Token::ZeroOrMore => return true,
            token => match number.get(position) {
                Some(&c) if token.accepts(c) => position += 1,
                _ => return false,
            },
        }
    }
    position == number.len()
}

/// Numero che esce sul trunk se il pattern prende `number`: tolte le prime
/// `strip` cifre, solo [`DIAL_FILTER`], con `prepend` davanti. `None` se il
/// pattern non lo prende.
pub fn route_preview(pattern: &str, strip: u8, prepend: &str, number: &str) -> Option<String> {
    if !pattern_matches(pattern, number) {
        return None;
    }
    let rest: String = number
        .chars()
        .skip(usize::from(strip))
        .filter(|c| DIAL_FILTER.contains(*c))
        .collect();
    Some(format!("{prepend}{rest}"))
}

/// La trasformazione a parole: "toglie 1 cifra, aggiunge +39",
/// "nessuna modifica".
pub fn transformation_label(strip: u8, prepend: &str) -> String {
    let mut parts = Vec::new();
    match strip {
        0 => {}
        1 => parts.push("toglie 1 cifra".to_string()),
        strip => parts.push(format!("toglie {strip} cifre")),
    }
    if !prepend.is_empty() {
        parts.push(format!("aggiunge {prepend}"));
    }
    if parts.is_empty() {
        "nessuna modifica".to_string()
    } else {
        parts.join(", ")
    }
}

/// Il pattern a parole ("La cifra 0, poi una cifra da 0 a 9, poi uno o più
/// caratteri qualsiasi."); `None` se non è ben formato.
pub fn describe_pattern(pattern: &str) -> Option<String> {
    let tokens = tokens(pattern)?;
    if !pattern.starts_with('_') {
        return Some(format!("Esattamente il numero {pattern}."));
    }
    let mut parts: Vec<String> = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        // Elementi uguali consecutivi insieme: "3 cifre da 0 a 9", "le
        // cifre 00".
        let mut count = 1;
        while tokens.get(index + count) == Some(token)
            && !matches!(token, Token::OneOrMore | Token::ZeroOrMore)
        {
            count += 1;
        }
        let part = match token {
            Token::Literal(_) => {
                let mut literal = String::new();
                let mut end = index;
                while let Some(Token::Literal(c)) = tokens.get(end) {
                    literal.push(*c);
                    end += 1;
                }
                count = end - index;
                if count == 1 {
                    format!("la cifra {literal}")
                } else {
                    format!("le cifre {literal}")
                }
            }
            Token::Digit(lowest) if count == 1 => format!("una cifra da {lowest} a 9"),
            Token::Digit(lowest) => format!("{count} cifre da {lowest} a 9"),
            Token::Set(ranges) if set_words(ranges).chars().count() == 1 => {
                let digit = set_words(ranges);
                if count == 1 {
                    format!("la cifra {digit}")
                } else {
                    format!("{count} volte la cifra {digit}")
                }
            }
            Token::Set(ranges) if count == 1 => format!("una cifra fra {}", set_words(ranges)),
            Token::Set(ranges) => format!("{count} cifre fra {}", set_words(ranges)),
            Token::OneOrMore => "uno o più caratteri qualsiasi".to_string(),
            Token::ZeroOrMore => "qualsiasi seguito (anche nessun carattere)".to_string(),
        };
        parts.push(part);
        index += count;
        if matches!(token, Token::OneOrMore | Token::ZeroOrMore) {
            break;
        }
    }
    let text = parts.join(", poi ");
    let mut chars = text.chars();
    let first = chars.next()?;
    Some(format!("{}{}.", first.to_uppercase(), chars.as_str()))
}
