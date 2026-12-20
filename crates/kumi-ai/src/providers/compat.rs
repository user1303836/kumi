use crate::{
    error::LanguageModelError,
    http::{ByteStream, Fetch, FetchInit, Response},
};
use async_trait::async_trait;
use futures::StreamExt;
use kumi_common::js::{
    json::stringify,
    string::{trim, trim_start},
};
use regex::Regex;
use serde_json::{json, Value};
use std::{collections::HashMap, rc::Rc, sync::LazyLock};
const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Start,
    Thinking,
    Gap,
    Words,
}
#[derive(Default)]
pub struct ThinkSplitter {
    state: State,
    held: String,
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Split {
    pub reasoning: String,
    pub text: String,
}
pub fn think_splitter() -> ThinkSplitter {
    ThinkSplitter::default()
}
impl ThinkSplitter {
    /// Split only an answer opening with a thinking tag, however its tags arrive in chunks.
    pub fn push(&mut self, chunk: &str) -> Split {
        let mut output = Split::default();
        let all = std::mem::take(&mut self.held) + chunk;
        let mut input = all.as_str();
        while !input.is_empty() {
            if self.state == State::Start {
                let trimmed = trim_start(input);
                if let Some(rest) = trimmed.strip_prefix(OPEN) {
                    self.state = State::Thinking;
                    input = rest;
                    continue;
                }
                if trimmed.is_empty() || OPEN.starts_with(trimmed) {
                    self.held = input.into();
                    break;
                }
                self.state = State::Words;
            }
            if self.state == State::Thinking {
                if let Some(end) = input.find(CLOSE) {
                    output.reasoning.push_str(&input[..end]);
                    input = &input[end + CLOSE.len()..];
                    self.state = State::Gap;
                    continue;
                }
                let keep = (1..=input.len().min(CLOSE.len() - 1))
                    .rev()
                    .find(|&size| CLOSE.as_bytes().starts_with(&input.as_bytes()[input.len() - size..]))
                    .unwrap_or(0);
                output.reasoning.push_str(&input[..input.len() - keep]);
                self.held = input[input.len() - keep..].into();
                break;
            }
            if self.state == State::Gap {
                input = trim_start(input);
                if input.is_empty() {
                    break;
                }
                self.state = State::Words;
            }
            output.text.push_str(input);
            break;
        }
        output
    }
    pub fn flush(&mut self) -> Split {
        let rest = std::mem::take(&mut self.held);
        if self.state == State::Thinking {
            Split { reasoning: rest, text: String::new() }
        } else {
            Split { reasoning: String::new(), text: if self.state == State::Gap { String::new() } else { rest } }
        }
    }
}
struct CallId {
    id: String,
    synthetic: bool,
    indexed: bool,
    named: bool,
}

#[derive(Default)]
struct Mender {
    think: ThinkSplitter,
    ids: HashMap<u64, CallId>,
    by_id: HashMap<String, u64>,
    by_wire_index: HashMap<u64, u64>,
    latest: Option<u64>,
    lines: crate::sse::Lines,
    finished: bool,
    ended: bool,
    called: bool,
    separated: bool,
}
fn chunk(delta: Value, finish: Option<&str>) -> String {
    format!(
        "data: {}\n\n",
        stringify(&json!({"object":"chat.completion.chunk","choices":[{"index":0,"delta":delta,"finish_reason":finish}]}))
    )
}
impl Mender {
    fn mend_call(&mut self, call: &mut serde_json::Map<String, Value>) {
        if !call.get("function").is_some_and(Value::is_object) {
            call.insert("function".into(), json!({}));
        }
        let function = call.get_mut("function").unwrap().as_object_mut().unwrap();
        if let Some(args) = function.get_mut("arguments").filter(|args| !args.is_null() && !args.is_string()) {
            *args = Value::String(stringify(args));
        }
        let named = function.get("name").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        let given_id = call.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        // A server may start at 1, skip indices or supply them only for some calls. Keep
        // the server's indices separate from the ones we fill in so they can't collide.
        let wire = call
            .get("index")
            .and_then(Value::as_f64)
            .filter(|n| n.fract() == 0. && (0.0..=9_007_199_254_740_991.0).contains(n))
            .map(|n| n as u64);
        let existing = given_id.as_ref().and_then(|id| self.by_id.get(id).copied()).or_else(|| {
            if let Some(wire) = wire {
                if let Some(&index) = self.by_wire_index.get(&wire) {
                    // A late id can name a previously anonymous call. Two different
                    // explicit ids are separate even if a server reuses an index.
                    return (given_id.is_none() || self.ids[&index].synthetic).then_some(index);
                }
                // The first indexed fragment can supply the name or id missing
                // from the start. Conflicting names or ids start a separate call.
                let initial = self.ids.get(&wire)?;
                return (!initial.indexed && (given_id.is_none() || initial.synthetic) && (!named || !initial.named)).then_some(wire);
            }
            let last = self.latest?;
            (given_id.is_none() && (!named || !self.ids[&last].named)).then_some(last)
        });
        let index = existing.unwrap_or_else(|| {
            let mut next = wire.unwrap_or(self.ids.len() as u64);
            if self.ids.contains_key(&next) {
                next = self.ids.len() as u64;
                while self.ids.contains_key(&next) {
                    next += 1;
                }
            }
            next
        });
        if let Some(wire) = wire {
            self.by_wire_index.insert(wire, index);
        }
        let id = self.ids.entry(index).or_insert_with(|| CallId {
            id: given_id.clone().unwrap_or_else(|| format!("call_{}", &uuid::Uuid::new_v4().simple().to_string()[..16])),
            synthetic: given_id.is_none(),
            indexed: false,
            named: false,
        });
        id.named |= named;
        id.indexed |= wire.is_some();
        if let Some(given) = given_id {
            self.by_id.insert(given, index);
            // Keep emitting the original id, including a synthesized one already sent.
            id.synthetic = false;
        }
        call.insert("index".into(), json!(index));
        call.insert("id".into(), json!(id.id));
        self.latest = Some(index);
        self.called = true;
    }
    fn mend(&mut self, data: &str) -> String {
        let Ok(mut value) = serde_json::from_str::<Value>(data) else {
            return data.into();
        };
        let Some(choice) =
            value.get_mut("choices").and_then(Value::as_array_mut).and_then(|choices| choices.first_mut()).and_then(Value::as_object_mut)
        else {
            return data.into();
        };
        if choice.get("finish_reason").is_some_and(|reason| !reason.is_null()) {
            self.finished = true;
        }
        if let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut) {
            if delta.get("reasoning_content").is_some_and(Value::is_string) || delta.get("reasoning").is_some_and(Value::is_string) {
                self.separated = true;
            }
            if let Some(content) = delta.get("content").and_then(Value::as_str).filter(|s| !s.is_empty() && !self.separated) {
                let split = self.think.push(content);
                delta.insert("content".into(), json!(split.text));
                if !split.reasoning.is_empty() {
                    delta.insert("reasoning_content".into(), json!(split.reasoning));
                }
            }
            if let Some(calls) = delta.get_mut("tool_calls").and_then(Value::as_array_mut) {
                for call in calls {
                    if let Some(call) = call.as_object_mut() {
                        self.mend_call(call);
                    }
                }
            }
        }
        stringify(&value)
    }
    fn ending(&mut self) -> String {
        if self.ended {
            return String::new();
        }
        self.ended = true;
        let split = self.think.flush();
        let mut out = String::new();
        if !split.reasoning.is_empty() || !split.text.is_empty() {
            let mut delta = serde_json::Map::new();
            if !split.text.is_empty() {
                delta.insert("content".into(), json!(split.text));
            }
            if !split.reasoning.is_empty() {
                delta.insert("reasoning_content".into(), json!(split.reasoning));
            }
            out += &chunk(Value::Object(delta), None);
        }
        if !self.finished {
            self.finished = true;
            out += &chunk(json!({}), Some(if self.called { "tool_calls" } else { "stop" }));
        }
        if out.is_empty() {
            out
        } else {
            format!("\n{out}")
        }
    }
    fn line(&mut self, raw: &str) -> String {
        let Some(data) = raw.strip_prefix("data:") else {
            return format!("{raw}\n");
        };
        if trim(data) == "[DONE]" {
            return format!("{}data: [DONE]\n\n", self.ending());
        }
        format!("data: {}\n", self.mend(data.strip_prefix(' ').unwrap_or(data)))
    }
    fn push(&mut self, mut bytes: &[u8], flush: bool) -> Vec<u8> {
        let mut output = String::new();
        while let Some(text) = self.lines.next(&mut bytes) {
            output += &self.line(&text);
            if self.ended {
                return output.into_bytes();
            }
        }
        if flush {
            let text = self.lines.take();
            if !text.is_empty() {
                output += &self.line(&text);
            }
            output += &self.ending();
        }
        output.into_bytes()
    }
}
/// Normalize local chat streams' missing ids/indices, object arguments, inline thinking and finishes.
pub fn mend_stream(body: ByteStream) -> ByteStream {
    Box::pin(futures::stream::unfold((body, Mender::default(), false), |(mut body, mut mender, ended)| async move {
        if ended || mender.ended {
            return None;
        }
        loop {
            match body.next().await {
                Some(Ok(bytes)) => {
                    let out = mender.push(&bytes, false);
                    if !out.is_empty() {
                        return Some((Ok(out), (body, mender, false)));
                    }
                }
                Some(Err(error)) => return Some((Err(error), (body, mender, true))),
                None => {
                    let out = mender.push(&[], true);
                    return if out.is_empty() { None } else { Some((Ok(out), (body, mender, true))) };
                }
            }
        }
    }))
}
struct MendingFetch(Rc<dyn Fetch>);
#[async_trait(?Send)]
impl Fetch for MendingFetch {
    async fn fetch(&self, url: &str, init: FetchInit) -> Result<Response, LanguageModelError> {
        static STREAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""stream"\s*:\s*true"#).unwrap());
        let streamed = init.body.as_deref().is_some_and(|body| STREAMED.is_match(body));
        let mut response = self.0.fetch(url, init).await?;
        if response.ok() && streamed && url::Url::parse(url).is_ok_and(|url| url.path().ends_with("/chat/completions")) {
            response.body = response.body.map(mend_stream);
        }
        Ok(response)
    }
}
pub fn mending_fetch(base: Rc<dyn Fetch>) -> Rc<dyn Fetch> {
    Rc::new(MendingFetch(base))
}
