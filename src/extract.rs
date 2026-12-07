//! Pulls links and one-time codes out of a message, for tests and agents.

const KEYWORDS: &[&str] = &[
    "code",
    "otp",
    "pin",
    "passcode",
    "password",
    "passwort",
    "kennwort",
    "verif",
    "token",
    "one-time",
    "one time",
    "einmal",
    "bestätig",
    "confirm",
    "security",
    "sicherheit",
    "login",
    "log in",
    "sign in",
    "anmeld",
    "2fa",
    "mfa",
    "auth",
];

pub fn links(text: &str, html: &str) -> Vec<String> {
    let mut out = Vec::new();
    html_hrefs(html, &mut out);
    text_urls(text, &mut out);
    let mut seen = std::collections::HashSet::new();
    out.retain(|link| seen.insert(link.clone()));
    out
}

fn is_http(value: &str) -> bool {
    let lower = value.get(..8).unwrap_or(value).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn decode_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn html_hrefs(html: &str, out: &mut Vec<String>) {
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut pos = 0;
    while let Some(found) = lower[pos..].find("href") {
        let mut i = pos + found + 4;
        pos = i;
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let (start, end) = match bytes.get(i) {
            Some(&q @ (b'"' | b'\'')) => {
                let start = i + 1;
                let len = bytes[start..]
                    .iter()
                    .position(|&b| b == q)
                    .unwrap_or(bytes.len() - start);
                (start, start + len)
            }
            Some(_) => {
                let len = bytes[i..]
                    .iter()
                    .position(|&b| b.is_ascii_whitespace() || b == b'>')
                    .unwrap_or(bytes.len() - i);
                (i, i + len)
            }
            None => break,
        };
        let value = decode_entities(html[start..end].trim());
        if is_http(&value) {
            out.push(value);
        }
        pos = end;
    }
}

/// Byte spans of bare http(s) URLs in plain text.
fn url_spans(text: &str) -> Vec<(usize, usize)> {
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut pos = 0;
    while let Some(found) = lower[pos..].find("http") {
        let start = pos + found;
        let rest = &lower[start..];
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            pos = start + 4;
            continue;
        }
        let mut end = start
            + bytes[start..]
                .iter()
                .position(|&b| {
                    b.is_ascii_whitespace() || matches!(b, b'<' | b'>' | b'"' | b'\'' | b'`')
                })
                .unwrap_or(bytes.len() - start);
        loop {
            let url = &text[start..end];
            let Some(last) = url.chars().last() else {
                break;
            };
            let unbalanced = match last {
                ')' => url.matches('(').count() < url.matches(')').count(),
                ']' => url.matches('[').count() < url.matches(']').count(),
                '.' | ',' | ';' | ':' | '!' | '?' | '*' => true,
                _ => false,
            };
            if !unbalanced {
                break;
            }
            end -= last.len_utf8();
        }
        if end > start + 8 {
            spans.push((start, end));
        }
        pos = end.max(start + 4);
    }
    spans
}

fn text_urls(text: &str, out: &mut Vec<String>) {
    out.extend(
        url_spans(text)
            .into_iter()
            .map(|(s, e)| text[s..e].to_owned()),
    );
}

struct Token {
    start: usize,
    end: usize,
}

fn tokens(doc: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, b) in doc.bytes().enumerate() {
        match (b.is_ascii_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push(Token { start: s, end: i });
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(Token {
            start: s,
            end: doc.len(),
        });
    }
    out
}

fn has_keyword(lower: &[u8], from: usize, to: usize) -> bool {
    let window = &lower[from..to];
    KEYWORDS.iter().any(|k| {
        let k = k.as_bytes();
        window
            .windows(k.len())
            .enumerate()
            .any(|(i, w)| w == k && (from + i == 0 || !lower[from + i - 1].is_ascii_alphanumeric()))
    })
}

/// 3 when a keyword shortly precedes the span, 2 when one is nearby, else 0.
fn keyword_score(lower: &[u8], start: usize, end: usize) -> u8 {
    if has_keyword(lower, start.saturating_sub(40), start) {
        3
    } else if has_keyword(lower, start.saturating_sub(80), (end + 40).min(lower.len())) {
        2
    } else {
        0
    }
}

fn is_digits(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}

/// Candidate verification codes, best first: anything code-shaped near a word
/// like "code" or "verify", then bare 6 to 8 digit numbers.
pub fn codes(subject: &str, text: &str) -> Vec<String> {
    let mut doc = format!("{subject}\n{text}");
    for (s, e) in url_spans(&doc.clone()) {
        doc.replace_range(s..e, &" ".repeat(e - s));
    }
    let lower = doc.to_lowercase();
    let lower = if lower.len() == doc.len() {
        lower.into_bytes()
    } else {
        doc.to_ascii_lowercase().into_bytes()
    };
    let toks = tokens(&doc);
    let mut found: Vec<(u8, String)> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        let word = &doc[t.start..t.end];
        if let Some(next) = toks.get(i + 1) {
            let sep = &doc[t.end..next.start];
            let second = &doc[next.start..next.end];
            if (sep == "-" || sep == " ")
                && is_digits(word)
                && is_digits(second)
                && (3..=4).contains(&word.len())
                && (3..=4).contains(&second.len())
            {
                let score = keyword_score(&lower, t.start, next.end);
                if score > 0 {
                    found.push((score, doc[t.start..next.end].to_owned()));
                    i += 2;
                    continue;
                }
            }
        }
        let attached = doc.as_bytes().get(t.end).is_some_and(|&b| b == b'@')
            || (t.start > 0 && matches!(doc.as_bytes()[t.start - 1], b'@' | b'#' | b'.' | b'/'));
        let digits = is_digits(word);
        let mixed = !digits
            && (5..=10).contains(&word.len())
            && word.bytes().any(|b| b.is_ascii_digit())
            && word.bytes().any(|b| b.is_ascii_uppercase())
            && !word.bytes().any(|b| b.is_ascii_lowercase());
        if !attached && ((digits && (4..=8).contains(&word.len())) || mixed) {
            let score = keyword_score(&lower, t.start, t.end);
            if score > 0 {
                found.push((score, word.to_owned()));
            } else if digits && word.len() >= 6 {
                found.push((1, word.to_owned()));
            }
        }
        i += 1;
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| seen.insert(c.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_links_from_html_and_text() {
        let html = r#"<a href="https://app.test/verify?token=abc&amp;u=1">Verify</a>
            <a href='mailto:x@y.z'>mail</a> <A HREF=https://app.test/unsub>x</A> <a href="https://app.test/verify?token=abc&u=1">again</a>"#;
        let text = "Open https://app.test/reset?t=9. Or (https://app.test/help) and <http://localhost:3000/a>.";
        assert_eq!(
            links(text, html),
            [
                "https://app.test/verify?token=abc&u=1",
                "https://app.test/unsub",
                "https://app.test/reset?t=9",
                "https://app.test/help",
                "http://localhost:3000/a",
            ]
        );
    }

    #[test]
    fn finds_codes_near_keywords_first() {
        assert_eq!(
            codes("Your verification code", "Use 482913 to sign in."),
            ["482913"]
        );
        assert_eq!(
            codes("Welcome", "Order 1234567 shipped. Your code: 4821"),
            ["4821", "1234567"]
        );
        assert_eq!(
            codes("", "Dein Bestätigungscode lautet 123-456."),
            ["123-456"]
        );
        assert_eq!(codes("Login", "Your one-time code is X7K9P2"), ["X7K9P2"]);
        assert_eq!(codes("Sign in", "Code 123 456 expires soon"), ["123 456"]);
    }

    #[test]
    fn ignores_numbers_in_urls_addresses_and_unrelated_text() {
        assert!(
            codes(
                "Hi",
                "See https://x.test/t/938475 or mail user482913@x.test"
            )
            .is_empty()
        );
        assert!(codes("Invoice", "Total 2026 items, ref ABC").is_empty());
        assert!(codes("Your shipping update", "Parcel 4711 is on its way").is_empty());
    }
}
