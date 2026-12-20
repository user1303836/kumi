//! Part of the `@ai-sdk` replacement (see `ai/mod.rs`).

use super::{error::LanguageModelError, http::ByteStream};
use futures::{Stream, StreamExt};
use serde_json::Value;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub data: String,
    pub event: Option<String>,
    pub id: Option<String>,
}
/// Shared framing for provider SSE and the local-model normalizer in front of it.
#[derive(Default)]
pub(crate) struct Lines {
    line: Vec<u8>,
    skip_lf: bool,
    started: bool,
}
impl Lines {
    pub(crate) fn next(&mut self, bytes: &mut &[u8]) -> Option<String> {
        if bytes.is_empty() {
            return None;
        }
        // CR ends a line immediately. Its LF may arrive in a later read.
        if std::mem::take(&mut self.skip_lf) && bytes[0] == b'\n' {
            *bytes = &bytes[1..];
        }
        let Some(end) = memchr::memchr2(b'\r', b'\n', bytes) else {
            self.line.extend_from_slice(bytes);
            *bytes = &[];
            return None;
        };
        self.line.extend_from_slice(&bytes[..end]);
        self.skip_lf = bytes[end] == b'\r';
        *bytes = &bytes[end + 1..];
        Some(self.take())
    }

    pub(crate) fn take(&mut self) -> String {
        let mut text =
            String::from_utf8(std::mem::take(&mut self.line)).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned());
        if !std::mem::replace(&mut self.started, true) && text.starts_with('\u{feff}') {
            text.remove(0);
        }
        text
    }
}

/// Incremental eventsource parsing. A final event without a blank line is deliberately not flushed.
#[derive(Default)]
pub struct SseParser {
    lines: Lines,
    data: Vec<String>,
    event: Option<String>,
    id: Option<String>,
}
impl SseParser {
    pub fn push(&mut self, mut bytes: &[u8]) -> Vec<Event> {
        let mut events = Vec::new();
        while let Some(line) = self.lines.next(&mut bytes) {
            self.finish_line(&line, &mut events);
        }
        events
    }
    fn finish_line(&mut self, text: &str, events: &mut Vec<Event>) {
        if text.is_empty() {
            if !self.data.is_empty() {
                events.push(Event { data: self.data.join("\n"), event: self.event.take(), id: self.id.take() });
                self.data.clear();
            }
            self.event = None;
            self.id = None;
            return;
        }
        if text.starts_with(':') {
            return;
        }
        let (field, value) = text.split_once(':').map(|(key, value)| (key, value.strip_prefix(' ').unwrap_or(value))).unwrap_or((text, ""));
        match field {
            "data" => self.data.push(value.into()),
            "event" => self.event = if value.is_empty() { None } else { Some(value.into()) },
            "id" if !value.contains('\0') => self.id = Some(value.into()),
            _ => {}
        }
    }
}
/// secure-json-parse rejects keys that JavaScript could mistake for prototype mutation.
pub fn safe_json(text: &str) -> Result<Value, LanguageModelError> {
    let value = serde_json::from_str::<Value>(text)
        .map_err(|error| LanguageModelError::other(format!("JSON parsing failed: Text: {text}.\nError message: {error}")))?;
    fn forbidden(value: &Value) -> bool {
        match value {
            Value::Object(object) => {
                object.contains_key("__proto__")
                    || object.get("constructor").and_then(Value::as_object).is_some_and(|object| object.contains_key("prototype"))
                    || object.values().any(forbidden)
            }
            Value::Array(array) => array.iter().any(forbidden),
            _ => false,
        }
    }
    if forbidden(&value) {
        return Err(LanguageModelError::other("Object contains forbidden prototype property"));
    }
    Ok(value)
}
pub fn json_stream(body: ByteStream) -> impl Stream<Item = Result<Value, LanguageModelError>> {
    futures::stream::unfold((Some(body), SseParser::default(), VecDeque::new()), |(mut body, mut parser, mut pending)| async move {
        loop {
            if let Some(next) = pending.pop_front() {
                return Some((next, (body, parser, pending)));
            }
            match body.as_mut()?.next().await {
                Some(Ok(bytes)) => {
                    for event in parser.push(&bytes) {
                        if event.data.trim() == "[DONE]" {
                            body = None;
                            break;
                        }
                        pending.push_back(safe_json(&event.data));
                    }
                }
                Some(Err(error)) => return Some((Err(error), (body, parser, pending))),
                None => return None,
            }
        }
    })
}
