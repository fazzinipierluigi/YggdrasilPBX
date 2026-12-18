//! Maschera dei segreti nel registro (spec §14).

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use yggdrasil_vault::SecretValue;
use zeroize::Zeroizing;

/// Sostituisce con `***` ogni occorrenza del valore del segreto in una
/// qualunque delle forme che un servizio usa per rimandarlo:
///
/// - così com'è, e il base64 di `utente:valore` (modo `basic`);
/// - JSON-escaped, carattere per carattere e anche solo in parte: ogni
///   carattere può essere com'è, l'escape breve (`\/`, `\"`, `\\`, `\b`,
///   `\f`, `\n`, `\r`, `\t`) o `\uXXXX` con l'esadecimale in qualunque
///   caso (coppia surrogata oltre il piano base) — così `+` scritto
///   `\u002B` da System.Text.Json, o `<` scritto `\u003c` da Go;
/// - percent-encoded, anche in parte, con `%XX` in qualunque caso e `+` per
///   lo spazio (o `+` com'è).
///
/// Il testo si decodifica una volta per forma e l'occorrenza si cerca con
/// Knuth-Morris-Pratt: tempo lineare nel testo e nel valore, qualunque cosa
/// contenga il corpo. Un valore vuoto non si cerca. Le copie del valore
/// fatte qui si azzerano alla caduta.
///
/// Limiti noti (ADR-0008): trasformazioni arbitrarie (valore invertito,
/// hash, entità HTML, altre codifiche) e, nella forma JSON, una barra
/// rovescia del valore lasciata com'è subito prima di una lettera di escape
/// mentre il resto è escaped.
pub fn mask_secret(text: &str, secret: &SecretValue) -> String {
    mask_secrets(text, [secret])
}

/// Come [`mask_secret`] con più segreti insieme: le occorrenze di tutti, in
/// tutte le forme, si raccolgono prima e si sostituiscono in un solo giro.
/// Così un segreto contenuto in un altro non spezza l'occorrenza di quello
/// più lungo (mascherato uno dopo l'altro, il resto del più lungo resterebbe
/// in chiaro).
pub fn mask_secrets<'a>(text: &str, secrets: impl IntoIterator<Item = &'a SecretValue>) -> String {
    let secrets: Vec<&SecretValue> = secrets
        .into_iter()
        .filter(|secret| !secret.value.is_empty())
        .collect();
    if secrets.is_empty() {
        return text.to_string();
    }
    // Le forme del testo, decodificate una volta per tutti i segreti: com'è,
    // JSON, percent-encoding (con `+` com'è o spazio) e le due combinazioni.
    let raw = Decoded::identity(text);
    let json = json_decoded(&raw);
    let mut forms = vec![
        percent_decoded(&raw, false),
        percent_decoded(&raw, true),
        percent_decoded(&json, false),
        percent_decoded(&json, true),
    ];
    let percent_json: Vec<Decoded> = forms[..2].iter().map(json_decoded).collect();
    forms.extend(percent_json);
    forms.push(json);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for secret in secrets {
        let value: &str = &secret.value;
        let basic_raw = Zeroizing::new(format!(
            "{}:{}",
            secret.username.as_deref().unwrap_or(""),
            value
        ));
        let basic = Zeroizing::new(STANDARD.encode(basic_raw.as_bytes()));
        // Il valore e il base64 di `basic` (l'unica forma derivata) passano
        // per le stesse forme: un'intestazione `Authorization` rimandata
        // JSON-escaped o percent-encoded si maschera come il valore.
        for needle in [value.as_bytes(), basic.as_bytes()] {
            for form in std::iter::once(&raw).chain(&forms) {
                find_all(&form.bytes, needle, |start, end| {
                    ranges.push(form.span(start, end));
                });
            }
        }
    }
    replace_ranges(text, ranges)
}

/// Il testo decodificato in una forma: i byte e, per ognuno, l'intervallo
/// di byte del testo originale da cui viene.
struct Decoded {
    bytes: Zeroizing<Vec<u8>>,
    spans: Vec<(usize, usize)>,
}

impl Decoded {
    /// Il testo così com'è: ogni byte viene da sé stesso.
    fn identity(text: &str) -> Self {
        let mut out = Self::with_capacity(text.len());
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            out.push(byte, (i, i + 1));
        }
        out
    }

    /// L'intervallo del testo originale dei byte decodificati `from..to`.
    fn span(&self, from: usize, to: usize) -> (usize, usize) {
        (self.spans[from].0, self.spans[to - 1].1)
    }

    fn with_capacity(len: usize) -> Self {
        Self {
            bytes: Zeroizing::new(Vec::with_capacity(len)),
            spans: Vec::with_capacity(len),
        }
    }

    fn push(&mut self, byte: u8, span: (usize, usize)) {
        self.bytes.push(byte);
        self.spans.push(span);
    }

    fn push_char(&mut self, c: char, span: (usize, usize)) {
        let mut buf = [0u8; 4];
        for byte in c.encode_utf8(&mut buf).bytes() {
            self.push(byte, span);
        }
        buf.fill(0);
    }
}

fn hex4(bytes: &[u8], at: usize) -> Option<u16> {
    let digits = bytes.get(at..at + 4)?;
    let text = std::str::from_utf8(digits).ok()?;
    if !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u16::from_str_radix(text, 16).ok()
}

/// `\u` e quattro cifre esadecimali a `at`.
fn unicode_escape(bytes: &[u8], at: usize) -> Option<u16> {
    if bytes.get(at) == Some(&b'\\') && bytes.get(at + 1) == Some(&b'u') {
        hex4(bytes, at + 2)
    } else {
        None
    }
}

/// Le sequenze di escape JSON valide diventano il loro carattere; ogni altro
/// byte (anche una `\` che non apre un escape valido) resta com'è.
fn json_decoded(input: &Decoded) -> Decoded {
    let bytes: &[u8] = &input.bytes;
    let span = |from: usize, len: usize| input.span(from, from + len);
    let mut out = Decoded::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let short = match bytes.get(i + 1) {
                Some(b'"') => Some('"'),
                Some(b'\\') => Some('\\'),
                Some(b'/') => Some('/'),
                Some(b'b') => Some('\u{8}'),
                Some(b'f') => Some('\u{c}'),
                Some(b'n') => Some('\n'),
                Some(b'r') => Some('\r'),
                Some(b't') => Some('\t'),
                _ => None,
            };
            if let Some(c) = short {
                out.push_char(c, span(i, 2));
                i += 2;
                continue;
            }
            if let Some(unit) = unicode_escape(bytes, i) {
                let decoded = if (0xD800..0xDC00).contains(&unit) {
                    unicode_escape(bytes, i + 6)
                        .filter(|low| (0xDC00..0xE000).contains(low))
                        .and_then(|low| {
                            let code = 0x10000
                                + ((u32::from(unit) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            char::from_u32(code).map(|c| (c, 12))
                        })
                } else {
                    char::from_u32(u32::from(unit)).map(|c| (c, 6))
                };
                if let Some((c, len)) = decoded {
                    out.push_char(c, span(i, len));
                    i += len;
                    continue;
                }
            }
        }
        out.push(bytes[i], span(i, 1));
        i += 1;
    }
    out
}

/// `%XX` (esadecimale in qualunque caso) diventa il suo byte; con
/// `plus_space` anche `+` diventa uno spazio; ogni altro byte resta com'è.
fn percent_decoded(input: &Decoded, plus_space: bool) -> Decoded {
    let bytes: &[u8] = &input.bytes;
    let span = |from: usize, len: usize| input.span(from, from + len);
    let mut out = Decoded::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let pair = bytes.get(i + 1..i + 3).filter(|_| bytes[i] == b'%');
        if let Some(pair) = pair
            && pair.iter().all(u8::is_ascii_hexdigit)
            && let Some(byte) = std::str::from_utf8(pair)
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte, span(i, 3));
            i += 3;
            continue;
        }
        let byte = if plus_space && bytes[i] == b'+' {
            b' '
        } else {
            bytes[i]
        };
        out.push(byte, span(i, 1));
        i += 1;
    }
    out
}

/// Ogni occorrenza di `needle` in `hay` (anche sovrapposte) come
/// `(inizio, fine)`, con Knuth-Morris-Pratt: O(|hay| + |needle|).
fn find_all(hay: &[u8], needle: &[u8], mut found: impl FnMut(usize, usize)) {
    if needle.is_empty() || needle.len() > hay.len() {
        return;
    }
    let mut fail = vec![0usize; needle.len()];
    let mut k = 0;
    for i in 1..needle.len() {
        while k > 0 && needle[i] != needle[k] {
            k = fail[k - 1];
        }
        if needle[i] == needle[k] {
            k += 1;
        }
        fail[i] = k;
    }
    let mut k = 0;
    for (i, &byte) in hay.iter().enumerate() {
        while k > 0 && byte != needle[k] {
            k = fail[k - 1];
        }
        if byte == needle[k] {
            k += 1;
        }
        if k == needle.len() {
            found(i + 1 - k, i + 1);
            k = fail[k - 1];
        }
    }
}

/// `text` con ogni intervallo (unendo quelli sovrapposti, allargati ai
/// confini di carattere) sostituito da `***`.
fn replace_ranges(text: &str, mut ranges: Vec<(usize, usize)>) -> String {
    if ranges.is_empty() {
        return text.to_string();
    }
    ranges.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut current: Option<(usize, usize)> = None;
    let flush = |out: &mut String, copied: &mut usize, (start, end): (usize, usize)| {
        let mut start = start.max(*copied);
        while start > *copied && !text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = end.min(text.len());
        while end < text.len() && !text.is_char_boundary(end) {
            end += 1;
        }
        out.push_str(&text[*copied..start]);
        out.push_str("***");
        *copied = end.max(*copied);
    };
    for (start, end) in ranges {
        current = match current {
            Some((s, e)) if start < e => Some((s, e.max(end))),
            Some(previous) => {
                flush(&mut out, &mut copied, previous);
                Some((start, end))
            }
            None => Some((start, end)),
        };
    }
    if let Some(last) = current {
        flush(&mut out, &mut copied, last);
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_vault::SecretKind;

    fn secret(user: Option<&str>, value: &str) -> SecretValue {
        SecretValue {
            kind: SecretKind::Basic,
            username: user.map(str::to_string),
            value: value.to_string().into(),
        }
    }

    #[test]
    fn masks_plain_and_base64() {
        let s = secret(Some("mario"), "hunter2");
        let b64 = STANDARD.encode("mario:hunter2");
        let text = format!("a hunter2 b {b64} c hunter2");
        assert_eq!(mask_secret(&text, &s), "a *** b *** c ***");
    }

    /// Modo `query`: il valore esce percent-encoded nell'URL; un server che
    /// rimanda l'URL nella risposta lo mostra così (anche con l'esadecimale
    /// minuscolo).
    #[test]
    fn masks_percent_encoded_form() {
        let s = secret(None, "ab+c/d==");
        let text = "url=https://h.example/x?key=ab%2Bc%2Fd%3D%3D e ab%2bc%2fd%3d%3d e ab+c/d==";
        let masked = mask_secret(text, &s);
        assert_eq!(masked, "url=https://h.example/x?key=*** e *** e ***");
    }

    /// Un'API che rimanda il valore dentro un JSON lo scrive escaped: `\/`
    /// (PHP), `\"` e `\\`, caratteri non ASCII e di controllo come
    /// `\uXXXX` (esadecimale minuscolo o maiuscolo, coppie surrogate).
    #[test]
    fn masks_json_escaped_forms() {
        let s = secret(None, "ab/cd\"x\\y\u{e8}\u{1f600}\nz");
        for form in [
            "ab\\/cd\\\"x\\\\y\\u00e8\\ud83d\\ude00\\nz",
            "ab\\/cd\\\"x\\\\y\\u00E8\\uD83D\\uDE00\\nz",
            "ab/cd\\\"x\\\\y\u{e8}\u{1f600}\\nz",
            "ab\\/cd\\\"x\\\\y\u{e8}\u{1f600}\\nz",
            "ab/cd\\\"x\\\\y\\u00e8\\ud83d\\ude00\\nz",
        ] {
            let text = format!("{{\"t\":\"{form}\"}}");
            assert_eq!(mask_secret(&text, &s), "{\"t\":\"***\"}", "{form}");
        }
    }

    /// `quote()` di Python e simili lasciano `/` com'è.
    #[test]
    fn masks_percent_form_keeping_slash() {
        let s = secret(None, "ab/c+d");
        let text = "q=ab/c%2Bd e ab/c%2bd";
        assert_eq!(mask_secret(text, &s), "q=*** e ***");
    }

    /// System.Text.Json (ASP.NET Core) scrive `+` come `\u002B`; Go
    /// scrive `<`, `>` e `&` come `\u003c` e così via.
    #[test]
    fn masks_ascii_written_as_unicode_escape() {
        let s = secret(None, "ab+cd<e&f>==");
        let text = r#"{"t":"ab\u002Bcd\u003Ce\u0026f\u003E\u003D="}"#;
        assert_eq!(mask_secret(text, &s), r#"{"t":"***"}"#);
    }

    #[test]
    fn masks_mixed_case_unicode_escapes() {
        let s = secret(None, "a+b+c");
        let text = r#"x a\u002Bb\u002bc y"#;
        assert_eq!(mask_secret(text, &s), "x *** y");
    }

    #[test]
    fn masks_partial_slash_escaping() {
        let s = secret(None, "a/b/c/d");
        let text = r#"[a\/b/c\/d]"#;
        assert_eq!(mask_secret(text, &s), "[***]");
    }

    #[test]
    fn masks_escaped_quote_inside_secret() {
        let s = secret(None, "ab\"cd");
        let text = r#"{"t":"ab\"cd"}"#;
        assert_eq!(mask_secret(text, &s), r#"{"t":"***"}"#);
    }

    #[test]
    fn masks_non_bmp_as_surrogates_any_case() {
        let s = secret(None, "k\u{1f600}z");
        for text in [r"k\ud83d\ude00z", r"k\uD83D\uDE00z", r"k\uD83d\ude00z"] {
            assert_eq!(mask_secret(text, &s), "***", "{text}");
        }
    }

    #[test]
    fn masks_percent_mixed_case_and_plus_for_space() {
        let s = secret(None, "a/b+c d");
        for text in ["a%2fb%2Bc%20d", "a%2Fb%2bc+d", "a/b%2bc+d"] {
            assert_eq!(mask_secret(text, &s), "***", "{text}");
        }
    }

    /// Un corpo costruito per far lavorare il confronto (quasi-occorrenze
    /// ripetute) resta lineare: 256 KiB in ben meno di un secondo.
    #[test]
    fn adversarial_body_is_bounded() {
        let value = format!("{}B", "A".repeat(4095));
        let s = secret(None, &value);
        let mut text = String::new();
        while text.len() < 256 * 1024 {
            text.push_str("\\u0041A%41+");
        }
        let started = std::time::Instant::now();
        let masked = mask_secret(&text, &s);
        assert_eq!(masked, text);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
    }

    /// Un segreto dentro un altro: l'esterno si maschera tutto, in qualunque
    /// ordine arrivino, com'è e JSON-escaped.
    #[test]
    fn nested_secrets_mask_the_outer_whole() {
        let inner = secret(None, "abc");
        let outer = secret(None, "abc/XYZ+tail");
        for secrets in [[&inner, &outer], [&outer, &inner]] {
            for (text, expected) in [
                ("x abc/XYZ+tail y abc z", "x *** y *** z"),
                (r#"{"t":"abc\/XYZ\u002Btail"}"#, r#"{"t":"***"}"#),
            ] {
                assert_eq!(mask_secrets(text, secrets), expected, "{text}");
            }
        }
    }

    /// Un'eco che mescola le due forme: escape JSON di un valore
    /// percent-encoded, o percent-encoding di un JSON escaped.
    #[test]
    fn masks_json_and_percent_mixed() {
        let s = secret(None, "a/b+c");
        for text in ["a%2Fb\\u002Bc", "a\\/b%2bc", "a%5C%2Fb%2Bc", "a%5cu002fb+c"] {
            assert_eq!(mask_secret(text, &s), "***", "{text}");
        }
    }

    /// Il base64 di `basic` rimandato JSON-escaped (`\/`, `\u002B`) o
    /// percent-encoded (`%2B`, `%2F`) si maschera come il valore.
    #[test]
    fn masks_basic_base64_in_every_form() {
        let s = secret(Some("mario"), "p100\u{fe}\u{ff}?");
        let b64 = STANDARD.encode("mario:p100\u{fe}\u{ff}?");
        assert_eq!(b64, "bWFyaW86cDEwMMO+w78/");
        for text in [
            r#"{"auth":"Basic bWFyaW86cDEwMMO+w78\/"}"#,
            r#"{"auth":"Basic bWFyaW86cDEwMMO\u002Bw78\/"}"#,
            "auth=Basic%20bWFyaW86cDEwMMO%2Bw78%2F",
            "auth=Basic+bWFyaW86cDEwMMO%2bw78%2f",
            "auth=Basic bWFyaW86cDEwMMO%2Bw78\\/",
        ] {
            let masked = mask_secret(text, &s);
            assert!(masked.contains("***"), "{text}: {masked}");
            assert!(!masked.contains("bWFyaW86"), "{text}: {masked}");
        }
    }

    #[test]
    fn empty_value_untouched() {
        assert_eq!(mask_secret("abc", &secret(None, "")), "abc");
    }
}
