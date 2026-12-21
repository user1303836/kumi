//! The same local microphone and whisper.cpp pipeline as the TUI. The
//! WebView receives a meter and the final words, never raw microphone audio.
use kumi::{
    config::{load_settings_file, load_tools_dir},
    voice::{create_voice_control, VoiceControlOptions, VoiceIo},
};
use kumi_media::voice::{self, ListenOptions, Listening, VoiceOptions, WriteDownOptions};
use kumi_types::{daw::DawId, system};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tauri::{ipc::Channel, State};
use tokio::sync::oneshot;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    id: u32,
    language: String,
    system_language: String,
    microphone: Option<String>,
    microphones: Vec<String>,
}

#[derive(Deserialize)]
pub struct Take {
    id: u32,
    language: String,
    microphone: Option<String>,
    daw: Option<String>,
    names: Vec<String>,
}

struct Active {
    id: u32,
    io: VoiceIo,
    stop: Option<oneshot::Sender<()>>,
    done: oneshot::Receiver<()>,
}

#[derive(Default)]
struct Slot {
    next: u32,
    options: Option<Options>,
    active: Option<Active>,
    closed: bool,
}

#[derive(Default)]
pub struct Voice(Mutex<Slot>);

impl Voice {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn reset(&self) {
        let mut slot = self.lock();
        slot.next = slot.next.wrapping_add(1);
        slot.options = None;
        if let Some(active) = &slot.active {
            active.io.signal.cancel();
        }
    }

    pub async fn shutdown(&self) {
        self.lock().closed = true;
        self.reset();
        let active = self.lock().active.take();
        if let Some(active) = active {
            let _ = tokio::time::timeout(Duration::from_secs(2), active.done).await;
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.reset();
    }
}

// VoiceControl and the transcriber use thread-local callbacks. Borrow the
// runtime from a blocking worker only while the dictation panel is in use.
#[tauri::command]
pub async fn voice_options(voice: State<'_, Voice>) -> Result<Options, String> {
    let id = {
        let mut slot = voice.lock();
        if slot.closed || slot.active.is_some() {
            return Err("Finish the current dictation before opening another.".into());
        }
        slot.next = slot.next.wrapping_add(1);
        slot.options = None;
        slot.next
    };
    let env = system::process_env();
    let tools_dir = load_tools_dir(&env).map_err(|e| e.to_string())?;
    let settings_file = load_settings_file(&env).map_err(|e| e.to_string())?;
    let options = tauri::async_runtime::spawn_blocking(move || {
        let control = create_voice_control(VoiceControlOptions { env: Some(env), tools_dir, settings_file, ..Default::default() });
        let choices = control.choices();
        let mut microphones = tokio::runtime::Handle::current().block_on(control.microphones()).unwrap_or_default();
        if let Some(mic) = &choices.microphone {
            if !microphones.contains(mic) {
                microphones.push(mic.clone());
            }
        }
        Options {
            id,
            system_language: control.system_language().into(),
            language: choices.language,
            microphone: choices.microphone,
            microphones,
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut slot = voice.lock();
    if slot.closed || slot.next != id {
        return Err("Reopen dictation to choose a microphone.".into());
    }
    slot.options = Some(options.clone());
    Ok(options)
}

struct Microphone(Listening);
impl Drop for Microphone {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

async fn dictate(take: Take, io: VoiceIo, mut stop: oneshot::Receiver<()>, updates: Channel<Value>) -> Result<Option<String>, String> {
    let env = system::process_env();
    let options = VoiceOptions {
        tools_dir: load_tools_dir(&env).map_err(|e| e.to_string())?,
        env: Some(env),
        profile: take.daw.as_deref().and_then(DawId::parse).map(|id| *id.profile()),
        signal: Some(io.signal.clone()),
        on_fetch: Some(io.on_fetch),
        on_progress: Some(io.on_progress),
        ..Default::default()
    };
    let mic = Microphone(
        voice::listen(ListenOptions { voice: options.clone(), microphone: take.microphone, ffmpeg: None })
            .await
            .map_err(|e| e.to_string())?,
    );
    let since = Instant::now();
    let mut sample = tokio::time::interval(Duration::from_millis(80));
    sample.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let ended = mic.0.ended();
    tokio::pin!(ended);
    loop {
        tokio::select! {
            biased;
            _ = io.signal.cancelled() => {
                mic.0.cancel();
                // Wait for ffmpeg to release the device before app shutdown.
                let _ = mic.0.stop().await;
                return Ok(None);
            },
            _ = &mut stop => break,
            error = &mut ended => {
                if let Some(error) = error {
                    return Err(error.to_string());
                }
                break
            }
            _ = sample.tick() => {
                let reading = json!({"phase":"listening","level":mic.0.level(),"seconds":mic.0.seconds()});
                updates.send(reading).map_err(|e| e.to_string())?;
                if since.elapsed() >= Duration::from_secs(120) || (mic.0.spoke() && mic.0.quiet_ms() >= 3000.) {
                    break;
                }
            }
        }
    }
    let heard = mic.0.stop().await;
    if io.signal.is_cancelled() {
        return Ok(None);
    }
    updates.send(json!({"phase":"writing"})).map_err(|e| e.to_string())?;
    let write = WriteDownOptions { voice: options, language: Some(take.language), names: take.names };
    voice::write_down(heard, write).await.map(Some).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn voice_record(voice: State<'_, Voice>, take: Take, updates: Channel<Value>) -> Result<Option<String>, String> {
    let output = updates.clone();
    let progress: kumi_media::programs::OnFetch = Arc::new(move |text| {
        let _ = output.send(json!({"phase":"progress","text":text}));
    });
    let io = VoiceIo { signal: Default::default(), on_fetch: progress.clone(), on_progress: progress };
    let (stop, requested) = oneshot::channel();
    let (finished, done) = oneshot::channel();
    {
        let mut slot = voice.lock();
        // A cancelled or superseded panel cannot start a delayed recording.
        let Some(options) = slot.options.as_ref().filter(|o| o.id == take.id && !slot.closed) else { return Ok(None) };
        if take.microphone.as_ref().is_some_and(|mic| !options.microphones.contains(mic))
            || !["auto", "en", &options.language, &options.system_language].contains(&take.language.as_str())
            || take.names.len() > 12
            || take.names.iter().any(|name| name.chars().count() > 40)
        {
            return Err("Choose an available microphone and language.".into());
        }
        slot.options = None;
        slot.active = Some(Active { id: take.id, io: io.clone(), stop: Some(stop), done });
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let result = tokio::runtime::Handle::current().block_on(dictate(take, io, requested, updates));
        let _ = finished.send(());
        result
    })
    .await;
    if voice.lock().active.take().is_none_or(|active| active.io.signal.is_cancelled()) {
        return Ok(None);
    }
    result.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn voice_stop(voice: State<'_, Voice>, id: u32) {
    if let Some(active) = voice.lock().active.as_mut().filter(|a| a.id == id) {
        if let Some(stop) = active.stop.take() {
            let _ = stop.send(());
        }
    }
}

#[tauri::command]
pub fn voice_cancel(voice: State<'_, Voice>, id: u32) {
    let mut slot = voice.lock();
    if slot.options.as_ref().is_some_and(|o| o.id == id) {
        slot.options = None;
    }
    if let Some(active) = slot.active.as_ref().filter(|a| a.id == id) {
        active.io.signal.cancel();
    }
}
