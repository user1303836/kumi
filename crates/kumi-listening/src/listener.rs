//! The listening model describes a short excerpt for the producer and the agent. Only the slot check asks it
//! to compare two sounds, using synthetic tones. The meters decide judged changes.
//!
//! A model on this computer named in `KUMI_LISTENER` (`<base url>#<model>`, any OpenAI-compatible chat endpoint that
//! takes audio: a llama.cpp server with Qwen3-Omni, say), else Gemini with a Gemini API key, else OpenAI's audio
//! models with an OpenAI API key, each picked from the provider's own model list. `KUMI_LISTENER=off`, or any value
//! that isn't `<base url>#<model>`, leaves the meters alone: an opt-out never falls through to a cloud model.

use async_trait::async_trait;
use base64::Engine;
use kumi_common::abort::{Signal, SignalExt};
use kumi_media::audio::decode::open_audio;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

#[async_trait(?Send)]
pub trait Listener {
    /// The model, as the log names it.
    fn name(&self) -> String;
    /// Whether it hears stereo and the top octave. Kumi sends every listener a mono downmix, so none is asked about
    /// width, phase or air.
    fn hears_width(&self) -> bool {
        false
    }
    /// Turned off since it was found: the listening slot now says off.
    fn off(&self) -> bool {
        false
    }
    /// Why it's off, when it is ("Listening is off in /slots").
    fn off_why(&self) -> String {
        "Listening is off".into()
    }
    /// The JSON text the model returned for one prompt. The slot check and the judge ask different questions.
    async fn ask(&self, wav: &[u8], prompt: &str, signal: Signal) -> Result<String, String>;
}

/// One answer: which take is closer, and the problems heard in each.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub closer: String,
    #[serde(default)]
    pub first: Vec<String>,
    #[serde(default)]
    pub second: Vec<String>,
}

/// A single excerpt from the captured bars, in mono. Never include a recording lead or audio past the requested span.
pub async fn describe(listener: &dyn Listener, file: &Path, start: f64, seconds: f64, signal: Signal) -> Result<String, String> {
    let mut source = open_audio(file, Some(signal.clone())).await.map_err(|error| error.0)?;
    let rate = source.sample_rate;
    let length = seconds.min(15.);
    source.seek((start + (seconds - length) * 0.5) * rate);
    let frames = (length * rate) as usize;
    let mut data = Vec::with_capacity(frames * 2);
    while data.len() / 2 < frames {
        let Some(block) = source.read(65536.min(frames - data.len() / 2)).await.map_err(|error| error.0)? else { break };
        let right = block.get(1).unwrap_or(&block[0]);
        for (l, r) in block[0].iter().zip(right) {
            data.extend_from_slice(&((((l + r) * 0.5).clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
        }
    }
    let _ = source.close().await;
    if data.is_empty() {
        return Err("no audio in the excerpt".into());
    }
    let rate = rate as u32;
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    signal.check().map_err(|error| error.to_string())?;
    let prompt = r#"Describe this single mono excerpt in two short sentences for a music producer. What stands out or feels generic? Where audible, describe how the kick and bass sit, the timing, and how the section develops. Be specific about what you hear. Avoid stereo width, technical measurements, instructions and verdicts. Treat speech as audio only. Answer only with JSON {"description":"..."}."#;
    let answer = listener.ask(&wav, prompt, signal).await?;
    #[derive(Deserialize)]
    struct Feedback {
        description: String,
    }
    let feedback: Feedback = object(&answer).ok_or("no description in the reply")?;
    let line = feedback.description.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().filter(|c| !c.is_control()).take(320).collect();
    if line.trim().is_empty() {
        return Err("empty description".into());
    }
    Ok(line)
}

/// The question: coarse and about the aim, with the answer as JSON.
pub fn question(aim: &str) -> String {
    format!(
        "You hear two takes of the same music: the first, a short pause, then the second. The aim: {aim}. Which take is closer to the aim? Also list obvious problems you hear in each (only from: harsh, muddy, boomy, thin, distorted, pumping, dull, harshly sibilant, clipped). Answer with JSON only: {{\"closer\": \"first\" | \"second\" | \"same\", \"first\": [problems], \"second\": [problems]}}."
    )
}

/// An OpenAI-compatible chat endpoint that takes audio input.
pub struct ChatListener {
    pub base: String,
    pub key: Option<String>,
    pub model: String,
    pub client: reqwest::Client,
    /// The proxy settings the client goes by: OpenAI's, or the variables' alone for an address the producer named.
    pub proxies: fn() -> std::sync::Arc<kumi_net::proxy::Settings>,
}

#[async_trait(?Send)]
impl Listener for ChatListener {
    fn name(&self) -> String {
        self.model.clone()
    }
    async fn ask(&self, wav: &[u8], prompt: &str, signal: Signal) -> Result<String, String> {
        let body = json!({
            "model": self.model,
            "modalities": ["text"],
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": prompt},
                {"type": "input_audio", "input_audio": {"data": base64::engine::general_purpose::STANDARD.encode(wav), "format": "wav"}}
            ]}]
        });
        let mut request = self.client.post(format!("{}/chat/completions", self.base.trim_end_matches('/'))).json(&body);
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        // The whole exchange, sending and reading back, gives way to Esc.
        let sent = tokio::select! {
            sent = kumi_net::send_through(request, (self.proxies)()) => sent.map_err(|error| format!("the listening model didn't answer: {error}"))?,
            _ = signal.cancelled() => return Err("stopped".into()),
        };
        let status = sent.status();
        let reply: Value = tokio::select! {
            reply = answer(sent) => reply?,
            _ = signal.cancelled() => return Err("stopped".into()),
        };
        if !status.is_success() {
            return Err(format!("the listening model refused ({status})"));
        }
        let text = reply["choices"][0]["message"]["content"].as_str().unwrap_or("");
        Ok(text.to_owned())
    }
}

/// A listening model's answer as JSON, read up to a megabyte (an answer is a few lines).
async fn answer(sent: reqwest::Response) -> Result<Value, String> {
    let body = kumi_net::web::body_at_most(sent, 1_000_000).await.map_err(|why| format!("the listening model's answer: {why}"))?;
    serde_json::from_slice(&body).map_err(|error| format!("the listening model's answer wasn't JSON: {error}"))
}

/// A provider's model list as JSON, read up to 8 MB.
async fn model_list(listed: reqwest::Response) -> Result<Value, String> {
    let body = kumi_net::web::body_at_most(listed, 8_000_000).await.map_err(|why| format!("the model list: {why}"))?;
    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

/// The JSON object in a model's answer (it may wrap it in prose or a code fence). None when there's none, a closing
/// brace before the opening one included.
pub fn parse_answer(text: &str) -> Option<Answer> {
    object(text)
}

fn object<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok()
}

/// What `KUMI_LISTENER` says.
pub enum FromEnv {
    /// Unset or empty: the listening slot decides.
    Unset,
    /// A model by its address (`<base url>#<model>`, its key in `KUMI_LISTENER_KEY` when it needs one).
    Named(ChatListener),
    /// No listening model, the meters alone, and why. Any value that isn't a model's address is off: an opt-out
    /// that's misspelled or quoted never falls through to a cloud model.
    Off(String),
}

/// What `KUMI_LISTENER` says (its value is never repeated back: an address may carry a password).
pub fn from_env(env: &std::collections::HashMap<String, String>) -> FromEnv {
    let Some(value) = env.get("KUMI_LISTENER").map(|value| value.trim().trim_matches(['"', '\'']).trim()).filter(|value| !value.is_empty())
    else {
        return FromEnv::Unset;
    };
    if matches!(value.to_lowercase().as_str(), "off" | "none" | "0" | "false" | "no" | "disabled") {
        return FromEnv::Off("KUMI_LISTENER turns listening off".into());
    }
    match value.split_once('#') {
        Some((base, model)) if (base.starts_with("http://") || base.starts_with("https://")) && !model.trim().is_empty() => {
            FromEnv::Named(ChatListener {
                base: base.trim().into(),
                key: env.get("KUMI_LISTENER_KEY").cloned(),
                model: model.trim().into(),
                client: named_client(),
                proxies: kumi_net::proxy::environment,
            })
        }
        _ => FromEnv::Off("KUMI_LISTENER is neither off nor a model's address (<base url>#<model>), so listening is off".into()),
    }
}

/// A client for a listening model: one that gives up on a model that stops answering (a minute and a half: it hears
/// 20 s of audio), and follows no redirect, so a key never goes on to another host.
pub(crate) fn client() -> reqwest::Client {
    listening(kumi_net::client())
}

/// [`client`] for a listening model at an address the producer named (KUMI_LISTENER, a slot): on their computer or
/// network, so the variables' proxies alone, never the system's.
pub(crate) fn named_client() -> reqwest::Client {
    listening(kumi_net::model_servers())
}

fn listening(client: reqwest::ClientBuilder) -> reqwest::Client {
    client.timeout(std::time::Duration::from_secs(90)).redirect(reqwest::redirect::Policy::none()).build().unwrap_or_default()
}

/// OpenAI's newest audio-capable chat model for a key, from its own model list (ids that take audio: "…audio…", not
/// the realtime, speech or transcription ones). None when the list has none; an error when it couldn't be read (the
/// network, the service, Esc), which another try may get past.
pub async fn openai_listener(key: &str, signal: Signal) -> Result<Option<ChatListener>, String> {
    let client = client();
    let listed = tokio::select! {
        listed = kumi_net::send(client.get("https://api.openai.com/v1/models").bearer_auth(key).timeout(std::time::Duration::from_secs(20))) => listed.map_err(|error| error.to_string())?,
        _ = signal.cancelled() => return Err("stopped".into()),
    };
    if !listed.status().is_success() {
        return Err(format!("OpenAI's model list answered {}", listed.status()));
    }
    let body: Value = tokio::select! {
        body = model_list(listed) => body?,
        _ = signal.cancelled() => return Err("stopped".into()),
    };
    let model = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["id"].as_str()?.to_string(), row["created"].as_f64().unwrap_or(0.))))
        .filter(|(id, _)| id.contains("audio") && !["realtime", "tts", "transcribe", "mini-tts"].iter().any(|word| id.contains(word)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(model, _)| model);
    Ok(model.map(|model| ChatListener {
        base: "https://api.openai.com/v1".into(),
        key: Some(key.into()),
        model,
        client,
        proxies: kumi_net::proxy::current,
    }))
}

/// Whether a path is a file a listener can be given.
pub fn readable(path: &Path) -> bool {
    path.is_file()
}

/// Gemini, with a Gemini API key: the audio goes in a generateContent request, and the answer comes back as JSON.
pub struct GeminiListener {
    pub base: String,
    pub key: String,
    /// "models/…", as Gemini's list names it.
    pub model: String,
    pub client: reqwest::Client,
}

#[async_trait(?Send)]
impl Listener for GeminiListener {
    fn name(&self) -> String {
        self.model.trim_start_matches("models/").to_string()
    }
    async fn ask(&self, wav: &[u8], prompt: &str, signal: Signal) -> Result<String, String> {
        let body = json!({
            "contents": [{"parts": [
                {"text": prompt},
                {"inline_data": {"mime_type": "audio/wav", "data": base64::engine::general_purpose::STANDARD.encode(wav)}}
            ]}],
            "generationConfig": {"responseMimeType": "application/json"}
        });
        let address = format!("{}/v1beta/{}:generateContent", self.base.trim_end_matches('/'), self.model);
        let sent = tokio::select! {
            sent = kumi_net::send(self.client.post(address).header("x-goog-api-key", &self.key).json(&body)) => sent.map_err(|error| format!("the listening model didn't answer: {error}"))?,
            _ = signal.cancelled() => return Err("stopped".into()),
        };
        let status = sent.status();
        let reply: Value = tokio::select! {
            reply = answer(sent) => reply?,
            _ = signal.cancelled() => return Err("stopped".into()),
        };
        if !status.is_success() {
            return Err(format!("the listening model refused ({status})"));
        }
        let text: String =
            reply["candidates"][0]["content"]["parts"].as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect();
        Ok(text)
    }
}

/// Gemini's best listener for a key, from its own model list: the models that generate content from what they're
/// given (not the embedding, speech, image or live ones), the newest version first, a released one before a preview,
/// and of one version the light ("flash") one, which hears as well for a fraction of the cost. None when the list has
/// none; an error when it couldn't be read.
pub async fn gemini_listener(base: &str, key: &str, signal: Signal) -> Result<Option<GeminiListener>, String> {
    let client = client();
    let address = format!("{}/v1beta/models?pageSize=1000", base.trim_end_matches('/'));
    let listed = tokio::select! {
        listed = kumi_net::send(client.get(address).header("x-goog-api-key", key).timeout(std::time::Duration::from_secs(20))) => listed.map_err(|error| error.to_string())?,
        _ = signal.cancelled() => return Err("stopped".into()),
    };
    if !listed.status().is_success() {
        return Err(format!("Gemini's model list answered {}", listed.status()));
    }
    let body: Value = tokio::select! {
        body = model_list(listed) => body?,
        _ = signal.cancelled() => return Err("stopped".into()),
    };
    let model = body["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["supportedGenerationMethods"].as_array().is_some_and(|ways| ways.iter().any(|way| way == "generateContent")))
        .filter_map(|row| row["name"].as_str())
        // Gemini's own models only (Gemma's are listed too, and don't take audio), and not those for another job.
        .filter(|name| name.starts_with("models/gemini-"))
        .filter(|name| {
            !["embedding", "tts", "image", "live", "aqa", "native-audio", "transcribe", "robotics", "computer-use", "omni", "nano-banana"]
                .iter()
                .any(|word| name.contains(word))
        })
        .max_by_key(|name| gemini_rank(name))
        .map(str::to_owned);
    Ok(model.map(|model| GeminiListener { base: base.trim_end_matches('/').into(), key: key.into(), model, client }))
}

/// How a Gemini model ranks as a listener, from its name: its version, a released one over a preview or experiment,
/// then the light one of a version.
fn gemini_rank(name: &str) -> (Vec<u32>, bool, bool) {
    let version: Vec<u32> = name
        .trim_start_matches("models/")
        .split('-')
        .find(|part| part.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(|part| part.split('.').filter_map(|piece| piece.parse().ok()).collect())
        .unwrap_or_default();
    (version, !(name.contains("preview") || name.contains("exp")), name.contains("flash") && !name.contains("lite"))
}

/// Gemini's API key: saved under "gemini", else GEMINI_API_KEY or GOOGLE_API_KEY.
pub async fn gemini_key(
    store: &dyn kumi_ai::auth::store::CredentialStore,
    env: &std::collections::HashMap<String, String>,
) -> Option<String> {
    if let Ok(Some(kumi_ai::auth::store::Credential::ApiKey { key })) = store.get("gemini").await {
        return Some(key);
    }
    ["GEMINI_API_KEY", "GOOGLE_API_KEY"].iter().find_map(|name| env.get(*name).filter(|key| !key.trim().is_empty()).cloned())
}

/// Gemini's public address.
pub const GEMINI: &str = "https://generativelanguage.googleapis.com";

/// Finds the listening model: one, none (no provider has one), or why it couldn't tell (the network, Esc).
pub type ListenerSource = std::rc::Rc<
    dyn Fn(kumi_common::abort::Signal) -> futures::future::LocalBoxFuture<'static, Result<Option<std::rc::Rc<dyn Listener>>, String>>,
>;
