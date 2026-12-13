//! A failed request, read for the reader: what kind of failure it is and a short line about it.
//!
//! The error the app hands [`crate::ChatPanel::finish`] is whatever its client produced. For a
//! provider that answered with an error status, `local-ai` always writes the status first,
//! `HTTP 401 Unauthorized: {reason}`, where the reason is the message the JSON body carried (with
//! the upstream provider's name in front when a gateway names one: `Google AI Studio: ...`), else
//! the raw body (a gateway's HTML page, JSON without a message), else nothing. The message can be
//! JSON itself: OpenRouter passes the upstream provider's body through. An error inside a 200
//! answer (an `error` event in the stream) has no status of its own: a numeric `code` stands in for
//! it, written the same way, and without one only the reason comes, with no `HTTP` in front.
//! Transport failures are the client's own words (`io: Connection refused`, `timeout: global`).
//! Shown as it is, that can be a wall of JSON. [`Problem::read`] turns it into a kind (a refused
//! key, a model not found, a limit, a provider down, a network failure) that the panel words in the
//! app's language, plus the status and the provider's message cut short. The whole text stays
//! available as the details, with anything that looks like a key taken out.
//!
//! Plain text parsing on purpose: no JSON parser comes with this crate for one field.

/// How long the provider's message may be in the short line.
const SHORT_CHARS: usize = 160;

/// How much of the raw error the details keep.
const DETAILS_CHARS: usize = 4_000;

/// What kind of failure, as far as the text tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    /// 401 or 403: the key is wrong, expired, or not allowed this model.
    KeyRefused,
    /// 404: the model or the address does not exist there.
    NotFound,
    /// 429: a rate limit or a quota.
    RateLimited,
    /// 5xx: the provider is down or overloaded.
    Unavailable,
    /// The provider took too long.
    Timeout,
    /// The provider could not be reached at all.
    Network,
    /// Some other answer of the provider's (a 400, an error inside the stream).
    Provider,
    /// Not a provider's answer: a sentence the app wrote itself, shown as it is.
    Other,
}

/// A failure, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    /// The HTTP status, when the text carries one.
    pub status: Option<u16>,
    /// The provider's message (or the whole text), on one line, cut short, without keys.
    pub message: String,
    /// The whole text, capped, without keys: what "Details" shows.
    pub details: String,
}

impl Problem {
    /// Reads the error text an app's client produced.
    pub fn read(raw: &str) -> Self {
        let clean = redact(raw.trim());
        let (status, rest) = match http_status(&clean) {
            Some((status, rest)) => (Some(status), rest),
            None => (json_number(&clean, "code").or_else(|| json_number(&clean, "status")), clean.as_str()),
        };
        let json_message = json_string(rest, "message");
        let message = match (&json_message, rest.find('{')) {
            // A prefix before the JSON is the provider's name ("SomeProvider: {...}").
            (Some(found), Some(at)) => {
                let prefix = rest[..at].trim().trim_end_matches(':').trim();
                if prefix.is_empty() || status.is_some() { found.clone() } else { format!("{prefix}: {found}") }
            }
            (Some(found), None) => found.clone(),
            (None, _) => strip_tags(rest),
        };
        let kind = match status {
            Some(401 | 403) => ProblemKind::KeyRefused,
            Some(404) => ProblemKind::NotFound,
            Some(408) => ProblemKind::Timeout,
            Some(429) => ProblemKind::RateLimited,
            Some(500..=599) => ProblemKind::Unavailable,
            // Another 4xx (some gateways answer a bad key with a 400): the words may still tell.
            Some(_) => match by_words(&clean) {
                Some(kind @ (ProblemKind::KeyRefused | ProblemKind::RateLimited | ProblemKind::NotFound)) => kind,
                _ => ProblemKind::Provider,
            },
            None => by_words(&clean).unwrap_or(if json_message.is_some() { ProblemKind::Provider } else { ProblemKind::Other }),
        };
        Self { kind, status, message: shorten(&message, SHORT_CHARS), details: shorten_keeping_lines(&clean, DETAILS_CHARS) }
    }

    /// The line under the sentence: the status and the provider's message, as far as there are any.
    pub fn line(&self) -> String {
        match (self.status, self.message.is_empty()) {
            (Some(status), false) => format!("HTTP {status} · {}", self.message),
            (Some(status), true) => format!("HTTP {status}"),
            (None, _) => self.message.clone(),
        }
    }

    /// Whether the details say more than the short line does.
    pub fn has_details(&self) -> bool {
        let line = self.line();
        self.details != line && self.details != self.message
    }

    /// Whether the connections form is the way out (a refused key, a model or address not found).
    pub fn wants_settings(&self) -> bool {
        matches!(self.kind, ProblemKind::KeyRefused | ProblemKind::NotFound)
    }
}

/// `HTTP 401 ...` at the start, as `local-ai` writes a provider's non-2xx: the status and what
/// comes after it (the reason phrase dropped).
fn http_status(text: &str) -> Option<(u16, &str)> {
    let after = text.strip_prefix("HTTP ")?;
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() != 3 {
        return None;
    }
    let status: u16 = digits.parse().ok()?;
    let rest = &after[3..];
    // "401 Unauthorized: body" - the body is after the first ": ", when there is one.
    let rest = rest.split_once(": ").map_or("", |(_, body)| body);
    Some((status, rest.trim()))
}

/// The first `"key": "value"` string in `text`, unescaped.
fn json_string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let after = text[from + at + needle.len()..].trim_start();
        from += at + needle.len();
        let Some(after) = after.strip_prefix(':') else { continue };
        let Some(body) = after.trim_start().strip_prefix('"') else { continue };
        let mut out = String::new();
        let mut chars = body.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out.trim().to_string()).filter(|found| !found.is_empty()),
                '\\' => match chars.next() {
                    Some('n' | 'r' | 't') => out.push(' '),
                    Some('u') => {
                        let code: String = chars.by_ref().take(4).collect();
                        out.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
                    }
                    Some(other) => out.push(other),
                    None => break,
                },
                _ => out.push(c),
            }
        }
        return None;
    }
    None
}

/// The first `"key": NNN` in `text` that is an HTTP status (Gemini's `"code": 429`).
fn json_number(text: &str, key: &str) -> Option<u16> {
    let needle = format!("\"{key}\"");
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        from += at + needle.len();
        let Some(after) = text[from..].trim_start().strip_prefix(':') else { continue };
        let digits: String = after.trim_start().chars().take_while(char::is_ascii_digit).collect();
        if let Ok(status) = digits.parse::<u16>()
            && (100..=599).contains(&status)
        {
            return Some(status);
        }
    }
    None
}

/// The kind a status-less text tells by its words (ureq's transport errors, the stream's reader,
/// a provider's message without its status).
fn by_words(text: &str) -> Option<ProblemKind> {
    let lower = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if has(&["timed out", "timeout", "deadline"]) {
        Some(ProblemKind::Timeout)
    } else if has(&[
        "connection refused",
        "connection failed",
        "connection reset",
        "host not found",
        "dns",
        "failed to lookup",
        "no route to host",
        "network is unreachable",
        "reading the answer failed",
    ]) || lower.starts_with("io: ")
    {
        Some(ProblemKind::Network)
    } else if has(&["invalid api key", "incorrect api key", "invalid_api_key", "unauthorized", "unauthenticated", "permission_denied"]) {
        Some(ProblemKind::KeyRefused)
    } else if has(&["rate limit", "rate-limit", "rate_limit", "too many requests", "quota", "resource_exhausted"]) {
        Some(ProblemKind::RateLimited)
    } else if has(&["model not found", "model_not_found", "does not exist"]) {
        Some(ProblemKind::NotFound)
    } else {
        None
    }
}

/// An HTML page as its words.
fn strip_tags(text: &str) -> String {
    if !text.trim_start().starts_with('<') {
        return text.to_string();
    }
    let mut out = String::new();
    let mut inside = false;
    for c in text.chars() {
        match c {
            '<' => {
                inside = true;
                out.push(' ');
            }
            '>' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// One line, at most `max` characters, with an ellipsis when cut.
fn shorten(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&line, max)
}

/// At most `max` characters, the lines kept.
fn shorten_keeping_lines(text: &str, max: usize) -> String {
    cut(text, max)
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// Anything that looks like a key, taken out: `sk-…` style tokens, Google's `AIza…`, a bearer
/// token and a `key=` query value. The client should never echo a key, but a provider might.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let next = [find_token(rest, "sk-"), find_token(rest, "AIza"), find_after(rest, "Bearer "), find_after(rest, "key=")]
            .into_iter()
            .flatten()
            .min_by_key(|(start, _)| *start);
        let Some((start, end)) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str("[redacted]");
        rest = &rest[end..];
    }
    out
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '*' | '.')
}

/// A token that starts with `prefix` (at a word start) and is long enough to be a key: its range.
fn find_token(text: &str, prefix: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(at) = text[from..].find(prefix) {
        let start = from + at;
        let word_start = text[..start].chars().next_back().is_none_or(|c| !is_key_char(c));
        let end = start + text[start..].find(|c: char| !is_key_char(c)).unwrap_or(text.len() - start);
        if word_start && end - start >= prefix.len() + 8 {
            return Some((start, end));
        }
        from = start + prefix.len();
    }
    None
}

/// The value after `marker` (a bearer token, a query's key): its range, the marker kept.
fn find_after(text: &str, marker: &str) -> Option<(usize, usize)> {
    let at = text.find(marker)? + marker.len();
    let end = at + text[at..].find(|c: char| !is_key_char(c)).unwrap_or(text.len() - at);
    (end > at).then_some((at, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_401_with_an_openai_body_is_a_refused_key_with_its_message() {
        let problem = Problem::read(r#"HTTP 401 Unauthorized: {"error":{"message":"Incorrect API key provided.","type":"invalid_request_error"}}"#);
        assert_eq!(problem.kind, ProblemKind::KeyRefused);
        assert_eq!(problem.status, Some(401));
        assert_eq!(problem.line(), "HTTP 401 · Incorrect API key provided.");
        assert!(problem.has_details());
        assert!(problem.wants_settings());
    }

    /// What `local-ai` writes today for a provider's error status: the status, then the reason it
    /// read from the body (the upstream provider's name in front), or nothing when the body was empty.
    #[test]
    fn local_ais_status_and_reason_read_as_a_kind_and_a_line() {
        let problem = Problem::read("HTTP 429 Too Many Requests: Google AI Studio: rate-limited upstream.");
        assert_eq!(problem.kind, ProblemKind::RateLimited);
        assert_eq!(problem.line(), "HTTP 429 · Google AI Studio: rate-limited upstream.");
        let bare = Problem::read("HTTP 401 Unauthorized");
        assert_eq!(bare.kind, ProblemKind::KeyRefused);
        assert_eq!(bare.line(), "HTTP 401");
        assert_eq!(bare.details, "HTTP 401 Unauthorized");
    }

    #[test]
    fn the_status_picks_the_kind() {
        for (raw, kind) in [
            ("HTTP 403 Forbidden: no", ProblemKind::KeyRefused),
            ("HTTP 404 Not Found: ", ProblemKind::NotFound),
            ("HTTP 429 Too Many Requests: slow down", ProblemKind::RateLimited),
            ("HTTP 503 Service Unavailable", ProblemKind::Unavailable),
            ("HTTP 400 Bad Request: {\"message\":\"bad field\"}", ProblemKind::Provider),
            ("HTTP 408 Request Timeout", ProblemKind::Timeout),
        ] {
            assert_eq!(Problem::read(raw).kind, kind, "{raw}");
        }
    }

    /// OpenRouter passes the upstream body through as the message: the status is inside it.
    /// A `"code"` that is text is no status: the 400 stays, and the words name the refused key.
    #[test]
    fn a_text_code_is_not_taken_for_a_status() {
        let problem = Problem::read(r#"HTTP 400 Bad Request: {"error":{"message":"x","code":"invalid_api_key"}}"#);
        assert_eq!(problem.status, Some(400));
        assert_eq!(problem.kind, ProblemKind::KeyRefused);
        assert_eq!(problem.line(), "HTTP 400 · x");
        let bare = Problem::read(r#"{"error":{"message":"x","code":"invalid_api_key"}}"#);
        assert_eq!(bare.status, None, "no number, no status");
    }

    /// Google's text status (`"status": "UNAUTHENTICATED"`) is not a number either: no status, and
    /// the kind from the word.
    #[test]
    fn a_text_status_names_the_kind_without_a_number() {
        let problem = Problem::read(r#"{"error":{"message":"Request had invalid authentication credentials.","status":"UNAUTHENTICATED"}}"#);
        assert_eq!(problem.status, None);
        assert_eq!(problem.kind, ProblemKind::KeyRefused);
        assert_eq!(problem.line(), "Request had invalid authentication credentials.");
    }

    #[test]
    fn a_status_inside_the_json_counts() {
        let problem = Problem::read(
            r#"Google: {"error":{"code":429,"message":"Resource has been exhausted (e.g. check quota).","status":"RESOURCE_EXHAUSTED"}}"#,
        );
        assert_eq!(problem.kind, ProblemKind::RateLimited);
        assert_eq!(problem.status, Some(429));
        assert_eq!(problem.message, "Resource has been exhausted (e.g. check quota).");
    }

    #[test]
    fn a_provider_prefix_stays_with_the_message_when_there_is_no_status() {
        let problem = Problem::read(r#"Acme: {"error":{"message":"bad things"}}"#);
        assert_eq!(problem.kind, ProblemKind::Provider);
        assert_eq!(problem.message, "Acme: bad things");
    }

    #[test]
    fn transport_failures_read_as_network_or_timeout() {
        assert_eq!(Problem::read("io: Connection refused (os error 10061)").kind, ProblemKind::Network);
        assert_eq!(Problem::read("host not found").kind, ProblemKind::Network);
        assert_eq!(Problem::read("timeout: global").kind, ProblemKind::Timeout);
        assert_eq!(Problem::read("reading the answer failed: timed out reading response").kind, ProblemKind::Timeout);
    }

    #[test]
    fn a_bare_provider_message_is_read_by_its_words() {
        assert_eq!(Problem::read("invalid api key").kind, ProblemKind::KeyRefused);
        assert_eq!(Problem::read("Rate limit reached for requests").kind, ProblemKind::RateLimited);
        assert_eq!(Problem::read("The model `gpt-9` does not exist").kind, ProblemKind::NotFound);
    }

    #[test]
    fn an_apps_own_sentence_is_other_and_shown_whole() {
        for raw in ["Configure a connection first.", "No AI connection yet. Open the AI settings and add one.", "The connection has no API key"] {
            let problem = Problem::read(raw);
            assert_eq!(problem.kind, ProblemKind::Other, "{raw}");
            assert_eq!(problem.line(), raw);
            assert!(!problem.has_details());
        }
    }

    #[test]
    fn a_long_page_is_cut_and_its_tags_dropped() {
        let raw = format!("HTTP 502 Bad Gateway: <html><body>{}</body></html>", "upstream error ".repeat(50));
        let problem = Problem::read(&raw);
        assert_eq!(problem.kind, ProblemKind::Unavailable);
        assert!(problem.message.chars().count() <= SHORT_CHARS && problem.message.ends_with('…'), "{}", problem.message);
        assert!(!problem.message.contains('<'), "{}", problem.message);
    }

    #[test]
    fn escapes_in_the_message_are_read() {
        let problem = Problem::read(r#"HTTP 400 Bad Request: {"error":{"message":"line \"one\"\nline two é"}}"#);
        assert_eq!(problem.message, "line \"one\" line two é");
    }

    #[test]
    fn keys_never_reach_the_line_or_the_details() {
        let raw = r#"HTTP 401 Unauthorized: {"error":{"message":"Incorrect API key provided: sk-proj-abcdefghijklmnop. Bearer abcdefghijk, ?key=AIzaSyA1234567890"}}"#;
        let problem = Problem::read(raw);
        for text in [problem.line(), problem.details.clone()] {
            for secret in ["sk-proj-abcdefghijklmnop", "abcdefghijk", "AIzaSyA1234567890"] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
            assert!(text.contains("[redacted]"), "{text}");
        }
    }

    #[test]
    fn words_that_only_start_like_a_key_stay() {
        assert_eq!(redact("ask-me and task-list"), "ask-me and task-list");
        assert_eq!(redact("sk-short"), "sk-short");
    }
}
