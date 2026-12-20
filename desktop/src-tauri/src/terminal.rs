//! Run the bundled Kumi TUI against a real pseudoterminal. Only the DAW is
//! selectable by the renderer. Commands, executables and shells are never inputs.
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::{
    io::{ErrorKind, Read, Write},
    sync::{Arc, Mutex, MutexGuard},
};
use tauri::{ipc::Response, State};

struct Process {
    id: u32,
    child: Box<dyn Child + Send + Sync>,
    pty: Box<dyn MasterPty + Send>,
    input: Arc<Mutex<Box<dyn Write + Send>>>,
    output: Arc<Mutex<Box<dyn Read + Send>>>,
}

#[derive(Default)]
struct Slot {
    active: Option<Process>,
    next_id: u32,
    closed: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Slot {
    fn process(&self, id: u32) -> Result<&Process, String> {
        self.active.as_ref().filter(|p| p.id == id).ok_or_else(|| "This Kumi terminal is closed.".into())
    }

    // Keep ownership through wait. An old read or cleanup cannot reap a newer
    // session, and Studio can safely reattach to the DAW when this returns.
    fn finish(&mut self, id: Option<u32>, force: bool) -> Result<(), String> {
        let Some(p) = self.active.as_mut().filter(|p| id.is_none_or(|id| p.id == id)) else {
            return Ok(());
        };
        if force && p.child.try_wait().map_err(|e| e.to_string())?.is_none() {
            p.child.kill().map_err(|e| e.to_string())?;
        }
        let status = p.child.wait().map_err(|e| e.to_string())?;
        self.active = None;
        if !force && !status.success() {
            return Err(format!("Kumi terminal exited with code {}.", status.exit_code()));
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Terminal(Arc<Mutex<Slot>>);

impl Terminal {
    pub fn reset(&self) -> Result<(), String> {
        lock(&self.0).finish(None, true)
    }

    pub fn shutdown(&self) {
        lock(&self.0).closed = true;
        let _ = self.reset();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols: cols.clamp(2, 1024), rows: rows.clamp(1, 512), pixel_width: 0, pixel_height: 0 }
}

fn command(daw: &str) -> Result<CommandBuilder, String> {
    let mut command = CommandBuilder::new(std::env::current_exe().map_err(|e| e.to_string())?);
    match daw {
        "chat" => command.arg("--inference-only"),
        "auto" => (),
        "live" | "ableton" | "reaper" | "renoise" | "soundcraft" => command.args(["--daw", daw]),
        _ => return Err("Unknown DAW for the terminal.".into()),
    }
    for name in ["KUMI_UI", "TMUX", "STY", "KITTY_WINDOW_ID", "WEZTERM_PANE", "COLUMNS", "LINES"] {
        command.env_remove(name);
    }
    command.env("KUMI_DESKTOP_TERMINAL", "1");
    command.env("TERM", "xterm-256color");
    command.env("TERM_PROGRAM", "Kumi");
    command.env("COLORTERM", "truecolor");
    Ok(command)
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn terminal_start(terminal: State<'_, Terminal>, daw: String, rows: u16, cols: u16) -> Result<u32, String> {
    let state = terminal.0.clone();
    blocking(move || {
        let mut slot = lock(&state);
        if slot.closed || slot.active.is_some() {
            return Err("Close the current terminal before starting a new one.".into());
        }
        let command = command(&daw)?;
        let pair = native_pty_system().openpty(size(cols, rows)).map_err(|e| e.to_string())?;
        let output = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let input = pair.master.take_writer().map_err(|e| e.to_string())?;
        let child = pair.slave.spawn_command(command).map_err(|e| e.to_string())?;
        slot.next_id = slot.next_id.wrapping_add(1);
        let id = slot.next_id;
        slot.active =
            Some(Process { id, child, pty: pair.master, input: Arc::new(Mutex::new(input)), output: Arc::new(Mutex::new(output)) });
        Ok(id)
    })
    .await
}

#[tauri::command]
pub async fn terminal_input(terminal: State<'_, Terminal>, id: u32, data: String, binary: bool) -> Result<(), String> {
    if data.len() > 1024 * 1024 {
        return Err("Paste less than 1 MiB at a time.".into());
    }
    let input = lock(&terminal.0).process(id)?.input.clone();
    blocking(move || {
        let bytes = if binary { data.chars().map(|c| c as u8).collect() } else { data.into_bytes() };
        lock(&input).write_all(&bytes).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn terminal_resize(terminal: State<'_, Terminal>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    lock(&terminal.0).process(id)?.pty.resize(size(cols, rows)).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn terminal_read(terminal: State<'_, Terminal>, id: u32) -> Result<Response, String> {
    // Pull one chunk only after xterm has parsed the last one. Raw bytes
    // preserve split UTF-8 sequences and bound memory while a view is hidden.
    let output = lock(&terminal.0).process(id)?.output.clone();
    let read = blocking(move || {
        let mut bytes = vec![0; 32 * 1024];
        let mut reader = lock(&output);
        loop {
            match reader.read(&mut bytes) {
                Ok(n) => {
                    bytes.truncate(n);
                    return Ok(bytes);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::BrokenPipe => return Ok(Vec::new()),
                Err(e) => return Err(e.to_string()),
            }
        }
    });
    // ConPTY can keep its output pipe open until the master itself is closed.
    #[cfg(windows)]
    let read = async {
        tokio::pin!(read);
        loop {
            if let Ok(result) = tokio::time::timeout(std::time::Duration::from_millis(250), &mut read).await {
                break result;
            }
            let mut slot = lock(&terminal.0);
            let Some(p) = slot.active.as_mut().filter(|p| p.id == id) else { break Ok(Vec::new()) };
            if p.child.try_wait().map_err(|e| e.to_string())?.is_some() {
                slot.finish(Some(id), false)?;
                break Ok(Vec::new());
            }
        }
    };
    let bytes = read.await?;
    if bytes.is_empty() {
        let state = terminal.0.clone();
        blocking(move || lock(&state).finish(Some(id), false)).await?;
    }
    Ok(Response::new(bytes))
}

#[tauri::command]
pub async fn terminal_stop(terminal: State<'_, Terminal>, id: u32) -> Result<(), String> {
    let state = terminal.0.clone();
    blocking(move || lock(&state).finish(Some(id), true)).await
}
