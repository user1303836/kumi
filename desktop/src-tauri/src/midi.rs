//! The musical clock and the physical connection live together. Rendering the
//! WebView, chatting or hiding the device cannot delay scheduled note-offs.
mod input;

use midir::{MidiOutput, MidiOutputConnection};
use serde::{Deserialize, Serialize};
use std::{
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::State;
use tokio::sync::oneshot;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Port {
    id: String,
    name: String,
    virtual_port: bool,
}

#[derive(Serialize)]
pub struct Status {
    playing: bool,
    port: Option<String>,
    channel: Option<u8>,
    beat: f64,
    beats: f64,
    repeat: bool,
    pending: bool,
    error: Option<String>,
}

#[derive(Deserialize)]
pub struct Note {
    note: u8,
    velocity: u8,
    start: f64,
    duration: f64,
}

#[derive(Clone, Copy)]
struct Edge {
    at: Duration,
    pitch: u8,
    velocity: u8, // zero for a release
}

struct Phrase {
    edges: Vec<Edge>,
    beats: f64,
    length: Duration,
    repeat: bool,
}

impl Phrase {
    fn new(bpm: f64, beats: f64, repeat: bool, mut notes: Vec<Note>) -> Result<Self, String> {
        if !(10.0..=500.0).contains(&bpm) || !(0.0625..=8192.0).contains(&beats) {
            return Err("Use 10–500 BPM and a phrase of 1/16 to 8192 quarter notes.".into());
        }
        // Chord Workshop's densest pulse has 32 slots of 32 twelve-note attacks.
        if !(1..=12_288).contains(&notes.len()) {
            return Err("A MIDI phrase needs 1 to 12,288 notes.".into());
        }
        for n in &notes {
            if n.note > 127
                || !(1..=127).contains(&n.velocity)
                || !(0.0..beats).contains(&n.start)
                || !n.duration.is_finite()
                || n.duration <= 0.0
            {
                return Err("Check the pitches, velocities and timing of the MIDI notes.".into());
            }
        }
        let time = |beat: f64| Duration::from_secs_f64(beat * 60.0 / bpm);
        let length = time(beats);
        // A MIDI 1 channel has no per-voice identity. End the previous note at
        // the next attack of the same pitch. A duplicate onset gets one voice.
        notes
            .sort_unstable_by(|a, b| a.start.total_cmp(&b.start).then(a.velocity.cmp(&b.velocity)).then(a.duration.total_cmp(&b.duration)));
        let mut next = [length; 128];
        let mut edges = Vec::with_capacity(notes.len() * 2);
        for n in notes.into_iter().rev() {
            let start = time(n.start);
            let end = time((n.start + n.duration).min(beats));
            if end <= start {
                return Err("A MIDI note is too short to play.".into());
            }
            let pitch = n.note;
            let limit = &mut next[usize::from(pitch)];
            if start < *limit {
                edges.push(Edge { at: start, pitch, velocity: n.velocity });
                edges.push(Edge { at: end.min(*limit), pitch, velocity: 0 });
                *limit = start;
            }
        }
        // At a shared boundary, release the old chord before the new attack.
        edges.sort_unstable_by_key(|e| (e.at, e.velocity != 0, e.pitch));
        Ok(Self { edges, beats, length, repeat })
    }
}

fn client() -> Result<MidiOutput, String> {
    MidiOutput::new("Kumi").map_err(|e| format!("Cannot start MIDI output. {e}"))
}

// Some backends recycle indices on hotplug. Require the same endpoint name
// as well as its id and never choose a different port on a failed lookup.
fn endpoint(direction: &str, id: &str, name: &str) -> String {
    format!("{direction}:{}:{id}:{name}", id.len())
}

trait Output {
    fn open(&mut self, port: &str) -> Result<(), String>;
    fn send(&mut self, bytes: [u8; 3]) -> Result<(), String>;
    fn keep_open(&self) -> bool;
    fn close(&mut self);
}

#[derive(Default)]
struct Hardware {
    // A DAW can subscribe to the virtual source before Play and keep the
    // assignment between auditions.
    source: Option<MidiOutputConnection>,
    destination: Option<MidiOutputConnection>,
}

impl Hardware {
    #[cfg(unix)]
    fn publish(&mut self) -> Result<(), String> {
        use midir::ext::VirtualOutput;
        if self.source.is_none() {
            self.source = Some(client()?.create_virtual("Kumi").map_err(|e| format!("Cannot create the Kumi MIDI source. {e}"))?);
        }
        Ok(())
    }
}

impl Output for Hardware {
    fn open(&mut self, port: &str) -> Result<(), String> {
        #[cfg(unix)]
        if port == "virtual" {
            return self.publish();
        }
        let midi = client()?;
        let target = midi
            .ports()
            .into_iter()
            .find(|p| midi.port_name(p).is_ok_and(|name| endpoint("out", &p.id(), &name) == port))
            .ok_or("The selected MIDI output is unavailable. Refresh outputs and choose a port.")?;
        self.destination = Some(midi.connect(&target, "Kumi").map_err(|e| format!("Cannot connect to the selected MIDI output. {e}"))?);
        Ok(())
    }

    fn send(&mut self, bytes: [u8; 3]) -> Result<(), String> {
        let connection = self.destination.as_mut().or(self.source.as_mut()).ok_or("MIDI output is closed.")?;
        connection.send(&bytes).map_err(|e| format!("MIDI delivery failed. Check the output and stop any held notes in your DAW. {e}"))
    }

    fn keep_open(&self) -> bool {
        // Dropping a midir WinMM connection calls midiOutReset on the entire
        // port. Keep a healthy handle between auditions and channel changes.
        cfg!(windows)
    }

    fn close(&mut self) {
        self.destination = None;
    }
}

#[derive(PartialEq)]
struct Route {
    port: String,
    channel: u8, // 1–16
}

struct Playing {
    phrase: Phrase,
    pending: Option<Phrase>,
    origin: Instant,
    index: usize,
}

impl Playing {
    fn deadline(&self) -> Instant {
        self.origin + self.phrase.edges.get(self.index).map_or(self.phrase.length, |edge| edge.at)
    }
}

#[derive(Default)]
struct Player<O: Output> {
    output: O,
    connected: bool,
    route: Option<Route>,
    playing: Option<Playing>,
    held: u128,
    error: Option<String>,
}

impl<O: Output> Player<O> {
    fn status(&self) -> Status {
        let p = self.playing.as_ref();
        let active = self.route.as_ref().filter(|_| p.is_some() || self.held != 0);
        Status {
            playing: p.is_some(),
            port: active.map(|r| r.port.clone()),
            channel: active.map(|r| r.channel),
            beat: p.map_or(0.0, |r| r.phrase.beats * (r.origin.elapsed().as_secs_f64() / r.phrase.length.as_secs_f64()).min(1.0)),
            beats: p.map_or(0.0, |r| r.phrase.beats),
            repeat: p.is_some_and(|r| r.phrase.repeat),
            pending: p.is_some_and(|r| r.pending.is_some()),
            error: self.error.clone(),
        }
    }

    fn play(&mut self, route: Route, phrase: Phrase, update: bool) -> Result<(), String> {
        if !(1..=16).contains(&route.channel) {
            return Err("Choose a MIDI channel from 1 to 16.".into());
        }
        if update {
            // A delayed edit must never restart a stopped loop or change routes.
            if let Some(p) = self.playing.as_mut().filter(|p| p.phrase.repeat && self.route.as_ref() == Some(&route)) {
                p.pending = Some(phrase);
                return Ok(());
            }
            return Err("The MIDI loop or its output changed. Press Play to start again.".into());
        }
        self.stop(false)?;
        if !self.connected || self.route.as_ref().is_none_or(|old| old.port != route.port) {
            self.output.open(&route.port)?;
            self.connected = true;
        }
        self.error = None;
        self.route = Some(route);
        let origin = Instant::now();
        self.playing = Some(Playing { phrase, pending: None, origin, index: 0 });
        self.advance(origin)
    }

    fn stop(&mut self, panic: bool) -> Result<(), String> {
        let result = self.release(panic);
        self.error = result.as_ref().err().cloned();
        result
    }

    fn release(&mut self, panic: bool) -> Result<(), String> {
        let Some(route) = &self.route else { return Ok(()) };
        if self.playing.take().is_none() && self.held == 0 && !panic {
            return Ok(());
        }
        if !self.connected {
            self.output.open(&route.port)?;
            self.connected = true;
        }
        // Attempt each release once per request. Keep unconfirmed notes on
        // the original route until a later Stop or Panic delivers them.
        let mut result = Ok(());
        let channel = route.channel - 1;
        let mut remaining = self.held;
        while remaining != 0 {
            let pitch = remaining.trailing_zeros() as u8;
            remaining &= remaining - 1;
            match self.output.send([0x80 | channel, pitch, 0]) {
                Ok(()) => self.held &= !(1u128 << pitch),
                Err(error) => result = result.and(Err(error)),
            }
        }
        if panic {
            // Only an explicit user panic may silence other sources on this channel.
            for control in [64, 123, 120] {
                result = result.and(self.output.send([0xb0 | channel, control, 0]));
            }
        }
        if result.is_err() || !self.output.keep_open() {
            // A disconnected device may need a fresh handle for the retry.
            self.output.close();
            self.connected = false;
        }
        result
    }

    fn advance(&mut self, now: Instant) -> Result<(), String> {
        if let Err(error) = self.emit(now) {
            let error = match self.stop(false) {
                Ok(()) => error,
                Err(release) => format!("{error} Releasing notes also failed. {release}"),
            };
            self.error = Some(error.clone());
            return Err(error);
        }
        Ok(())
    }

    fn emit(&mut self, now: Instant) -> Result<(), String> {
        let (Some(p), Some(route)) = (self.playing.as_mut(), &self.route) else { return Ok(()) };
        if now.saturating_duration_since(p.deadline()) > Duration::from_millis(250) {
            return Err("MIDI playback was interrupted. Press Play to restart.".into());
        }
        while p.deadline() <= now {
            if let Some(edge) = p.phrase.edges.get(p.index) {
                let mask = 1u128 << edge.pitch;
                let attack = edge.velocity != 0;
                if attack {
                    self.held |= mask;
                }
                let status = if attack { 0x90 } else { 0x80 };
                self.output.send([status | (route.channel - 1), edge.pitch, edge.velocity])?;
                if !attack {
                    self.held &= !mask;
                }
                p.index += 1;
            } else if p.phrase.repeat {
                // Absolute origins avoid drift even with a slightly late wakeup.
                p.origin += p.phrase.length;
                if let Some(replacement) = p.pending.take() {
                    p.phrase = replacement;
                }
                p.index = 0;
            } else {
                return self.stop(false);
            }
        }
        Ok(())
    }
}

impl<O: Output> Drop for Player<O> {
    fn drop(&mut self) {
        let _ = self.stop(false);
    }
}

// Construct, use and drop native handles on a single thread. A command wakes
// its timed receive immediately, even in the middle of a long rest.
type Task = Box<dyn FnOnce(&mut Player<Hardware>) + Send>;

fn run(commands: mpsc::Receiver<Task>) {
    let mut player = Player::default();
    loop {
        let _ = player.advance(Instant::now());
        let command = if let Some(p) = &player.playing {
            match commands.recv_timeout(p.deadline().saturating_duration_since(Instant::now())) {
                Ok(command) => command,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(command) = commands.recv() else { break };
            command
        };
        command(&mut player);
    }
}

#[derive(Default)]
enum Worker {
    #[default]
    Idle,
    Running(mpsc::Sender<Task>, thread::JoinHandle<()>),
    Closed,
}

#[derive(Default)]
pub struct Midi {
    worker: Mutex<Worker>,
    listener: input::Listener,
}

impl Midi {
    async fn call<T: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Player<Hardware>) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (reply, answer) = oneshot::channel();
        let stopped = "MIDI output has shut down.";
        {
            let mut worker = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*worker, Worker::Idle) {
                let (send, receive) = mpsc::channel();
                let thread = thread::Builder::new().name("kumi-midi".into()).spawn(move || run(receive)).map_err(|e| e.to_string())?;
                *worker = Worker::Running(send, thread);
            }
            let Worker::Running(send, _) = &*worker else { return Err(stopped.into()) };
            send.send(Box::new(move |player| {
                let _ = reply.send(task(player));
            }))
            .map_err(|_| stopped)?;
        }
        answer.await.map_err(|_| stopped)?
    }

    pub fn reset(&self) {
        if let Worker::Running(send, _) = &*self.worker.lock().unwrap_or_else(|e| e.into_inner()) {
            let _ = send.send(Box::new(|p| {
                let _ = p.stop(false);
            }));
        }
        self.listener.stop(false);
    }

    pub fn shutdown(&self) {
        let worker = std::mem::replace(&mut *self.worker.lock().unwrap_or_else(|e| e.into_inner()), Worker::Closed);
        if let Worker::Running(send, thread) = worker {
            drop(send);
            let _ = thread.join();
        }
        self.listener.stop(true);
    }
}

impl Drop for Midi {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[tauri::command]
pub async fn midi_ports(midi: State<'_, Midi>) -> Result<Vec<Port>, String> {
    #[cfg(unix)]
    let published = midi.call(|p| p.output.publish()).await;
    #[cfg(not(unix))]
    let _ = midi;
    // Scanning the driver while playing should not occupy the scheduler.
    tauri::async_runtime::spawn_blocking(move || {
        let mut ports = Vec::new();
        #[cfg(unix)]
        if published.is_ok() {
            ports.push(Port { id: "virtual".into(), name: "Kumi".into(), virtual_port: true });
        }
        let output = client()?;
        for port in output.ports() {
            if let Ok(name) = output.port_name(&port) {
                ports.push(Port { id: endpoint("out", &port.id(), &name), name, virtual_port: false });
            }
        }
        #[cfg(unix)]
        if ports.is_empty() {
            published?;
        }
        Ok(ports)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn midi_inputs() -> Result<Vec<Port>, String> {
    tauri::async_runtime::spawn_blocking(input::ports).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn midi_listen(midi: State<'_, Midi>, window: tauri::WebviewWindow, port: Option<String>) -> Result<(), String> {
    let listener = midi.listener.clone();
    tauri::async_runtime::spawn_blocking(move || listener.listen(window, port)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn midi_status(midi: State<'_, Midi>) -> Result<Status, String> {
    midi.call(|p| Ok(p.status())).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn midi_play(
    midi: State<'_, Midi>,
    port: String,
    channel: u8,
    bpm: f64,
    beats: f64,
    events: Vec<Note>,
    repeat: bool,
    update: Option<bool>,
) -> Result<(), String> {
    let phrase = Phrase::new(bpm, beats, repeat, events)?;
    midi.call(move |p| p.play(Route { port, channel }, phrase, update.unwrap_or(false))).await
}

#[tauri::command]
pub async fn midi_stop(midi: State<'_, Midi>) -> Result<(), String> {
    midi.call(|p| p.stop(false)).await
}

#[tauri::command]
pub async fn midi_panic(midi: State<'_, Midi>) -> Result<(), String> {
    midi.call(|p| p.stop(true)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Trace {
        sent: Vec<[u8; 3]>,
        fail_on: Vec<[u8; 3]>,
        opened: Vec<String>,
        closes: usize,
        persistent: bool,
    }

    impl Output for Trace {
        fn open(&mut self, port: &str) -> Result<(), String> {
            self.opened.push(port.to_owned());
            Ok(())
        }
        fn send(&mut self, bytes: [u8; 3]) -> Result<(), String> {
            self.sent.push(bytes);
            if self.fail_on.contains(&bytes) {
                return Err(format!("Rejected {bytes:?}."));
            }
            Ok(())
        }
        fn keep_open(&self) -> bool {
            self.persistent
        }
        fn close(&mut self) {
            self.closes += 1;
        }
    }

    fn route(channel: u8) -> Route {
        Route { port: "fixture".into(), channel }
    }

    fn note(note: u8, start: f64) -> Note {
        Note { note, start, duration: 2.0, velocity: 96 }
    }

    fn phrase(notes: Vec<Note>, repeat: bool) -> Phrase {
        Phrase::new(120.0, 2.0, repeat, notes).unwrap()
    }

    fn advance(p: &mut Player<Trace>) {
        let boundary = p.playing.as_ref().unwrap().deadline();
        p.advance(boundary).unwrap();
    }

    #[test]
    fn overlapping_notes_retrigger_and_live_edits_wait_for_the_wrap() {
        let mut p = Player::<Trace>::default();
        p.play(route(3), phrase(vec![note(60, 0.0), note(60, 1.0), note(60, 1.0)], true), false).unwrap();
        p.play(route(3), phrase(vec![note(62, 0.0)], false), true).unwrap();
        assert!(p.status().pending);
        advance(&mut p);
        assert_eq!(p.output.sent, [[0x92, 60, 96], [0x82, 60, 0], [0x92, 60, 96]]);
        advance(&mut p);
        assert_eq!(&p.output.sent[3..], [[0x82, 60, 0], [0x92, 62, 96]]);
        advance(&mut p);
        assert!(!p.status().playing);
        assert_eq!(p.output.sent.last(), Some(&[0x82, 62, 0]));
    }

    #[test]
    fn switching_channels_and_stopping_release_only_our_notes() {
        let mut p = Player::<Trace>::default();
        p.play(route(16), phrase(vec![note(127, 0.0)], true), false).unwrap();
        p.play(route(1), phrase(vec![note(0, 0.0)], true), false).unwrap();
        p.stop(false).unwrap();
        assert!(p.play(route(1), phrase(vec![note(62, 0.0)], true), true).is_err());
        assert_eq!(p.output.sent, [[0x9f, 127, 96], [0x8f, 127, 0], [0x90, 0, 96], [0x80, 0, 0]]);
        p.stop(true).unwrap();
        assert_eq!(&p.output.sent[4..], [[0xb0, 64, 0], [0xb0, 123, 0], [0xb0, 120, 0]]);
    }

    #[test]
    fn a_partial_attack_reports_cleanup_failures_and_panic_retries_the_unreleased_note() {
        let mut p = Player::<Trace>::default();
        let attack = [0x90, 64, 96];
        let release = [0x80, 60, 0];
        p.output.fail_on = vec![attack, release];
        let error = p.play(route(1), phrase(vec![note(60, 0.0), note(64, 0.0)], false), false).unwrap_err();
        assert!(error.contains(&format!("{attack:?}")) && error.contains(&format!("{release:?}")));
        assert_eq!(p.output.sent, [[0x90, 60, 96], attack, release, [0x80, 64, 0]]);
        assert!(!p.status().playing);
        assert_eq!(p.status().error, Some(error));
        assert_eq!(p.status().channel, Some(1));
        p.output.fail_on.clear();
        p.stop(true).unwrap();
        assert_eq!(&p.output.sent[4..], [release, [0xb0, 64, 0], [0xb0, 123, 0], [0xb0, 120, 0]]);
        assert_eq!(p.held, 0);
        assert!(p.status().error.is_none());
    }

    #[test]
    fn failed_stop_cannot_redirect_held_notes_and_retries_only_the_failed_release() {
        let mut p = Player::<Trace>::default();
        p.play(route(16), phrase(vec![note(60, 0.), note(127, 0.)], true), false).unwrap();
        let release = [0x8f, 127, 0];
        p.output.fail_on.push(release);
        assert!(p.stop(false).is_err());
        assert_eq!(&p.output.sent[2..], [[0x8f, 60, 0], release]);
        let other = Route { port: "other".into(), channel: 2 };
        assert!(p.play(other, phrase(vec![note(62, 0.)], true), false).is_err());
        assert_eq!(p.status().port.as_deref(), Some("fixture"));
        p.output.fail_on.clear();
        p.stop(false).unwrap();
        p.stop(false).unwrap();
        assert_eq!(&p.output.sent[4..], [release, release]);
        assert!(p.output.opened.iter().all(|port| port == "fixture"));
        assert_eq!(p.held, 0);
    }

    #[test]
    fn a_resetting_driver_stays_open_between_phrases_channels_and_stops() {
        let mut p = Player::<Trace>::default();
        p.output.persistent = true;
        p.play(route(4), phrase(vec![note(61, 0.)], false), false).unwrap();
        advance(&mut p);
        p.play(route(2), phrase(vec![note(62, 0.)], true), false).unwrap();
        p.stop(false).unwrap();
        assert_eq!(p.output.sent, [[0x93, 61, 96], [0x83, 61, 0], [0x91, 62, 96], [0x81, 62, 0]]);
        assert_eq!(p.output.opened, ["fixture"]);
        assert_eq!(p.output.closes, 0);
    }

    #[test]
    fn malformed_notes_never_reach_the_driver() {
        for bad in [note(128, 0.0), note(60, f64::NAN), note(60, 2.0), Note { velocity: 0, ..note(60, 0.0) }] {
            assert!(Phrase::new(120.0, 2.0, false, vec![bad]).is_err());
        }
    }
}
