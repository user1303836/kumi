//! Desktop file pickers and audition. No general renderer filesystem or shell access.
use crate::session::Studio;
use kumi_media::audio::player::Player;
use std::{io::Write, path::PathBuf, rc::Rc, sync::Mutex};
use tauri::{AppHandle, Manager, State};
use tokio::sync::{mpsc, oneshot};

type Sound = (String, f64, f64);
type Ack = oneshot::Sender<Result<(), String>>;
type Command = (Option<Sound>, Ack);

#[derive(Default)]
pub struct Audition(Mutex<Option<mpsc::Sender<Command>>>);

impl Audition {
    fn worker(&self) -> mpsc::Sender<Command> {
        self.0
            .lock()
            .unwrap()
            .get_or_insert_with(|| {
                let (tx, mut rx) = mpsc::channel::<Command>(16);
                std::thread::spawn(move || {
                    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
                    tokio::task::LocalSet::new().block_on(&rt, async move {
                        let player = Rc::new(Player::new());
                        while let Some((sound, done)) = rx.recv().await {
                            let player = player.clone();
                            if let Some((path, from, secs)) = sound {
                                tokio::task::spawn_local(async move {
                                    let _ = done.send(player.play(path, from, secs).await.map(|_| ()).map_err(|e| e.to_string()));
                                });
                                tokio::task::yield_now().await;
                            } else {
                                player.stop();
                                let _ = done.send(Ok(()));
                            }
                        }
                    });
                });
                tx
            })
            .clone()
    }
    async fn play(&self, sound: Option<Sound>) -> Result<(), String> {
        if sound.is_none() && self.0.lock().unwrap().is_none() {
            return Ok(());
        }
        let (tx, rx) = oneshot::channel();
        self.worker().send((sound, tx)).await.map_err(|_| "Audio unavailable.")?;
        rx.await.map_err(|_| "Audio stopped.")?
    }
}

#[tauri::command]
pub async fn preview(
    studio: State<'_, Studio>,
    generation: u64,
    audio: State<'_, Audition>,
    id: Option<String>,
    path: Option<String>,
) -> Result<(), String> {
    let target = studio.media(generation).await?.audio(id, path)?;
    audio.play(Some(target)).await
}
#[tauri::command]
pub async fn preview_stop(audio: State<'_, Audition>) -> Result<(), String> {
    audio.play(None).await
}

#[tauri::command]
pub async fn folders() -> Vec<String> {
    rfd::AsyncFileDialog::new()
        .pick_folders()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.path().to_string_lossy().into_owned())
        .collect()
}

#[tauri::command]
pub async fn files() -> Vec<String> {
    rfd::AsyncFileDialog::new()
        .pick_files()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.path().to_string_lossy().into_owned())
        .collect()
}

#[tauri::command]
pub async fn attachments() -> Vec<serde_json::Value> {
    rfd::AsyncFileDialog::new()
        .pick_files()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| kumi::tui::attach::attachment(p.path()).and_then(|a| serde_json::to_value(a).ok()))
        .collect()
}

#[tauri::command]
pub async fn save_file(name: String, bytes: Vec<u8>) -> Result<Option<String>, String> {
    if !matches!(std::path::Path::new(&name).extension().and_then(|e| e.to_str()), Some("mid" | "json" | "html" | "md"))
        || name.contains(['/', '\\'])
    {
        return Err("Unsupported file name.".into());
    }
    let Some(file) = rfd::AsyncFileDialog::new().set_file_name(name).save_file().await else { return Ok(None) };
    file.write(&bytes).await.map_err(|e| e.to_string())?;
    Ok(Some(file.path().display().to_string()))
}

// A DAW may keep its own reference to the dropped file. Never evict or replace these
// with a later take. A drag can start only from a finished, Kumi-owned MIDI export.
#[derive(Default)]
pub struct Handoff(Mutex<Option<PathBuf>>);
#[tauri::command]
pub async fn prepare_midi(app: AppHandle, handoff: State<'_, Handoff>, bytes: Vec<u8>) -> Result<String, String> {
    if !bytes.starts_with(b"MThd") || bytes.len() > 4_194_304 {
        return Err("Invalid MIDI phrase.".into());
    }
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("MIDI");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let path = dir.join(format!("Kumi-{stamp}.mid"));
    let mut file = std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
    file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
    *handoff.0.lock().unwrap() = Some(path.clone());
    Ok(path.display().to_string())
}

#[tauri::command]
pub async fn drag_midi(window: tauri::WebviewWindow, handoff: State<'_, Handoff>, file: String) -> Result<(), String> {
    let path = handoff.0.lock().unwrap().clone().filter(|p| p.to_string_lossy() == file).ok_or("Prepare the current phrase first.")?;
    let (tx, rx) = oneshot::channel();
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let result = (|| {
                #[cfg(target_os = "linux")]
                let source = &owner.gtk_window().map_err(|e| e.to_string())?;
                #[cfg(not(target_os = "linux"))]
                let source = &owner;
                drag::start_drag(
                    source,
                    drag::DragItem::Files(vec![path]),
                    drag::Image::Raw(include_bytes!("../icons/icon.png").to_vec()),
                    |_, _| {},
                    drag::Options::default(),
                )
                .map_err(|e| e.to_string())
            })();
            let _ = tx.send(result);
        })
        .map_err(|e| e.to_string())?;
    rx.await.map_err(|_| "Drag cancelled.")?
}
