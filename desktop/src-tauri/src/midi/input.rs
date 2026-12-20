//! An opt-in keyboard monitor. No input message is sent to a MIDI output.
use super::{endpoint, Port};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiInputPort};
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{async_runtime, Emitter, WebviewWindow};
use tokio::sync::watch;

fn client() -> Result<MidiInput, String> {
    MidiInput::new("Kumi keyboard").map_err(|e| format!("Cannot start MIDI input. {e}"))
}

fn describe(midi: &MidiInput, port: &MidiInputPort) -> Option<Port> {
    let name = midi.port_name(port).ok()?;
    // CoreMIDI and ALSA expose our own virtual source as an input too.
    // Filter it both on discovery and on connection.
    if name == "Kumi" || name.starts_with("Kumi:Kumi ") {
        return None;
    }
    Some(Port { id: endpoint("in", &port.id(), &name), name, virtual_port: false })
}

pub(super) fn ports() -> Result<Vec<Port>, String> {
    let midi = client()?;
    Ok(midi.ports().iter().filter_map(|port| describe(&midi, port)).collect())
}

#[derive(Default)]
struct Channel {
    pressed: u128,
    ringing: u128,
    pedal: bool,
}

#[derive(Default)]
struct Keyboard {
    channels: [Channel; 16],
    sounding: u128,
}

impl Keyboard {
    fn update(&mut self, bytes: &[u8]) -> Option<u128> {
        let &[status, key @ 0..=127, value @ 0..=127] = bytes else { return None };
        let channel = &mut self.channels[(status & 15) as usize];
        match (status & 0xf0, key, value) {
            (0x80, _, _) | (0x90, _, 0) => {
                channel.pressed &= !(1u128 << key);
                if !channel.pedal {
                    channel.ringing = channel.pressed;
                }
            }
            (0x90, _, _) => {
                channel.pressed |= 1u128 << key;
                channel.ringing |= 1u128 << key;
            }
            (0xb0, 64, _) | (0xb0, 121, _) => {
                channel.pedal = key == 64 && value >= 64;
                if !channel.pedal {
                    channel.ringing = channel.pressed;
                }
            }
            (0xb0, 120 | 123, _) => *channel = Channel::default(),
            _ => return None,
        }
        let next = self.channels.iter().fold(0, |mask, channel| mask | channel.ringing);
        let old = std::mem::replace(&mut self.sounding, next);
        (old != next).then_some(next)
    }
}

#[derive(Clone, Serialize)]
struct Notes<'a> {
    port: &'a str,
    notes: Vec<u8>,
}

struct Connection {
    _input: MidiInputConnection<()>,
    events: async_runtime::JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.events.abort();
    }
}

#[derive(Default)]
struct Session {
    connection: Option<Connection>,
    closed: bool,
}

#[derive(Clone, Default)]
pub(super) struct Listener(Arc<Mutex<Session>>);

impl Listener {
    pub(super) fn stop(&self, shutdown: bool) {
        let mut session = self.0.lock().unwrap_or_else(|e| e.into_inner());
        session.closed |= shutdown;
        session.connection = None;
    }

    pub(super) fn listen(&self, window: WebviewWindow, port: Option<String>) -> Result<(), String> {
        let mut session = self.0.lock().unwrap_or_else(|e| e.into_inner());
        session.connection = None;
        let Some(port) = port else { return Ok(()) };
        if session.closed {
            return Err("MIDI input has shut down.".into());
        }
        let mut midi = client()?;
        midi.ignore(Ignore::All); // SysEx, clock and active sensing
        let source = midi
            .ports()
            .into_iter()
            .find(|p| describe(&midi, p).is_some_and(|p| p.id == port))
            .ok_or("The selected MIDI input is unavailable. Refresh inputs and choose a port.")?;
        // Keep only the latest full state. A busy keyboard cannot build an
        // event backlog and the MIDI callback never enters the WebView.
        let (tx, mut rx) = watch::channel(0u128);
        let mut keyboard = Keyboard::default();
        let input = midi
            .connect(
                &source,
                "Kumi keyboard",
                move |_, bytes, _| {
                    if let Some(mask) = keyboard.update(bytes) {
                        let _ = tx.send(mask);
                    }
                },
                (),
            )
            .map_err(|e| format!("Cannot connect to the selected MIDI input. {e}"))?;
        let events = async_runtime::spawn(async move {
            while rx.changed().await.is_ok() {
                let mask = *rx.borrow_and_update();
                let notes = (0..128u8).filter(|n| mask & (1u128 << *n) != 0).collect();
                if window.emit("midi-notes", Notes { port: &port, notes }).is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(8)).await;
            }
        });
        session.connection = Some(Connection { _input: input, events });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pedals_and_releases_are_per_channel_even_on_the_same_pitch() {
        let mut keys = Keyboard::default();
        assert_eq!(keys.update(&[0x90, 128, 60]), None);
        assert_eq!(keys.update(&[0x90, 60, 96]), Some(1 << 60));
        assert_eq!(keys.update(&[0x9f, 60, 72]), None);
        assert_eq!(keys.update(&[0xb0, 64, 127]), None);
        assert_eq!(keys.update(&[0x90, 60, 0]), None);
        assert_eq!(keys.update(&[0x8f, 60, 64]), None);
        assert_eq!(keys.update(&[0x9f, 127, 64]), Some((1 << 60) | (1 << 127)));
        assert_eq!(keys.update(&[0xb0, 64, 0]), Some(1 << 127));
        assert_eq!(keys.update(&[0xbf, 123, 0]), Some(0));
    }
}
