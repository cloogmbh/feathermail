//! Search queries: `from:`, `to:`, `subject:`, `body:`, `tag:`, `message-id:`,
//! `is:read|unread|tagged`, `has:attachment`, quoted phrases and `-` or `!` negation.

use crate::mail::{Envelope, Summary};

/// Lowercased text per field, kept in memory so search never re-parses MIME.
#[derive(Debug, Clone, Default)]
pub struct SearchIndex {
    pub from: String,
    pub to: String,
    pub subject: String,
    pub body: String,
    pub message_id: String,
}

impl SearchIndex {
    pub fn new(summary: &Summary, envelope: &Envelope, body: &str) -> Self {
        let mut from = summary
            .from
            .as_ref()
            .map(|a| a.to_string())
            .unwrap_or_default();
        from.push(' ');
        from.push_str(&envelope.from);
        let to = summary
            .to
            .iter()
            .chain(&summary.cc)
            .chain(&summary.bcc)
            .map(|a| a.to_string())
            .chain(envelope.to.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        Self {
            from: from.to_lowercase(),
            to: to.to_lowercase(),
            subject: summary.subject.to_lowercase(),
            body: body.to_lowercase(),
            message_id: summary.message_id.to_lowercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Filter {
    Any(String),
    From(String),
    To(String),
    Subject(String),
    Body(String),
    MessageId(String),
    Tag(String),
    Read(bool),
    Tagged,
    Attachment,
}

#[derive(Debug, Clone, PartialEq)]
struct Term {
    negate: bool,
    filter: Filter,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    terms: Vec<Term>,
}

fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in input.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn filter(token: &str) -> Filter {
    let Some((field, value)) = token.split_once(':') else {
        return Filter::Any(token.to_owned());
    };
    let value = value.to_owned();
    match field {
        "from" => Filter::From(value),
        "to" | "cc" | "bcc" | "addressed" => Filter::To(value),
        "subject" => Filter::Subject(value),
        "body" => Filter::Body(value),
        "message-id" | "messageid" => Filter::MessageId(value),
        "tag" => Filter::Tag(value),
        "is" => match value.as_str() {
            "read" => Filter::Read(true),
            "unread" => Filter::Read(false),
            "tagged" => Filter::Tagged,
            _ => Filter::Any(token.to_owned()),
        },
        "has" if value.starts_with("attachment") => Filter::Attachment,
        _ => Filter::Any(token.to_owned()),
    }
}

/// Quotes a value with spaces so it stays one search term.
pub fn quote(value: &str) -> String {
    let value = value.replace('"', "");
    if value.contains(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value
    }
}

/// Appends the `wait` filters to existing search terms.
pub fn with_filters(
    mut terms: Vec<String>,
    to: Option<&str>,
    from: Option<&str>,
    subject: Option<&str>,
    contains: Option<&str>,
) -> String {
    for (field, value) in [("to", to), ("from", from), ("subject", subject)] {
        if let Some(v) = value {
            terms.push(format!("{field}:{}", quote(v)));
        }
    }
    if let Some(v) = contains {
        terms.push(quote(v));
    }
    terms.join(" ")
}

impl Query {
    pub fn parse(input: &str) -> Self {
        let terms = tokenize(&input.to_lowercase())
            .into_iter()
            .filter_map(|token| {
                let (negate, rest) = match token.strip_prefix(['-', '!']) {
                    Some(rest) if !rest.is_empty() => (true, rest.to_owned()),
                    _ => (false, token),
                };
                let filter = filter(&rest);
                let empty = matches!(&filter,
                    Filter::Any(v) | Filter::From(v) | Filter::To(v) | Filter::Subject(v)
                    | Filter::Body(v) | Filter::MessageId(v) | Filter::Tag(v) if v.is_empty());
                (!empty).then_some(Term { negate, filter })
            })
            .collect();
        Self { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn matches(&self, summary: &Summary, index: &SearchIndex) -> bool {
        self.terms.iter().all(|term| {
            let hit = match &term.filter {
                Filter::Any(v) => {
                    index.from.contains(v)
                        || index.to.contains(v)
                        || index.subject.contains(v)
                        || index.body.contains(v)
                        || index.message_id.contains(v)
                }
                Filter::From(v) => index.from.contains(v),
                Filter::To(v) => index.to.contains(v),
                Filter::Subject(v) => index.subject.contains(v),
                Filter::Body(v) => index.body.contains(v),
                Filter::MessageId(v) => index.message_id.contains(v),
                Filter::Tag(v) => summary.tags.iter().any(|t| t.eq_ignore_ascii_case(v)),
                Filter::Read(read) => summary.read == *read,
                Filter::Tagged => !summary.tags.is_empty(),
                Filter::Attachment => summary.attachments > 0,
            };
            hit != term.negate
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::Address;

    fn doc() -> (Summary, SearchIndex) {
        let summary = Summary {
            from: Some(Address {
                name: "Shop".into(),
                address: "shop@example.com".into(),
            }),
            to: vec![Address {
                name: String::new(),
                address: "alice@example.com".into(),
            }],
            subject: "Verify your email".into(),
            tags: vec!["Signup".into()],
            attachments: 1,
            ..Summary::default()
        };
        let envelope = Envelope {
            from: "bounce@example.com".into(),
            to: vec!["alice@example.com".into()],
            ..Default::default()
        };
        let index = SearchIndex::new(&summary, &envelope, "Your code is 123456. Welcome aboard!");
        (summary, index)
    }

    fn hit(q: &str) -> bool {
        let (s, i) = doc();
        Query::parse(q).matches(&s, &i)
    }

    #[test]
    fn matches_fields_and_free_text() {
        assert!(hit(""));
        assert!(hit("123456"));
        assert!(hit("from:shop@"));
        assert!(hit("from:bounce@example.com"));
        assert!(hit("to:alice subject:verify"));
        assert!(hit("subject:\"verify your\""));
        assert!(hit("\"welcome aboard\""));
        assert!(hit("tag:signup is:unread has:attachment is:tagged"));
        assert!(!hit("to:bob"));
        assert!(!hit("subject:\"your verify\""));
        assert!(!hit("is:read"));
        assert!(!hit("body:shop"));
    }

    #[test]
    fn negation_and_unknown_fields() {
        assert!(hit("-to:bob"));
        assert!(hit("!subject:invoice"));
        assert!(!hit("-from:shop"));
        assert!(!hit("\"re: nothing\""));
        assert!(Query::parse("subject:").is_empty());
    }
}
