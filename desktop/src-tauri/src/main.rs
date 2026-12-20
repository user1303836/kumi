#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]
mod design;
mod media;
mod midi;
mod session;
mod terminal;
mod voice;
struct Boot(std::time::Instant);

#[tauri::command]
fn first_frame(clock: tauri::State<'_, Boot>) -> f64 {
    let millis = clock.0.elapsed().as_secs_f64() * 1000.;
    if cfg!(debug_assertions) || std::env::var_os("KUMI_DESKTOP_TIMING").is_some() {
        eprintln!("Kumi desktop first frame {millis:.1} ms");
    }
    millis
}

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::Manager;

#[tauri::command]
fn quit(window: tauri::WebviewWindow) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

async fn close_studio(app: &tauri::AppHandle, page: Option<u64>) {
    let _ = media::preview_stop(app.state()).await;
    if let Err(error) = app.state::<session::Studio>().close(page).await {
        rfd::AsyncMessageDialog::new().set_title("Kumi session").set_description(error).set_level(rfd::MessageLevel::Warning).show().await;
    }
}

fn main() {
    let boot = Boot(std::time::Instant::now());
    kumi_types::version::set(kumi::KUMI_VERSION);
    if let Some(code) = std::env::args_os().nth(1).as_deref().and_then(|a| a.to_str()).and_then(kumi::workers::run) {
        std::process::exit(code)
    }
    if std::env::var_os("KUMI_DESKTOP_TERMINAL").as_deref() == Some(std::ffi::OsStr::new("1")) {
        std::process::exit(kumi::cli::main())
    }
    // This host also implements the library worker entry points. A desktop-only build
    // does not install the CLI next to it. Set these before starting any threads.
    if let Ok(exe) = std::env::current_exe() {
        for key in ["KUMI_LIBRARY_LEARNER_BIN", "KUMI_LIBRARY_MEASURE_BIN"] {
            if std::env::var_os(key).is_none() {
                std::env::set_var(key, &exe);
            }
        }
    }
    let loaded = AtomicBool::new(false);
    let quitting = AtomicBool::new(false);
    tauri::Builder::default()
        .manage(session::Studio::default())
        .manage(terminal::Terminal::default())
        .manage(boot)
        .manage(voice::Voice::default())
        .on_page_load(move |view, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                view.state::<midi::Midi>().reset();
                view.state::<voice::Voice>().reset();
                let _ = view.state::<terminal::Terminal>().reset();
                if loaded.swap(true, Ordering::SeqCst) {
                    let app = view.app_handle().clone();
                    let page = app.state::<session::Studio>().page();
                    tauri::async_runtime::spawn(async move {
                        close_studio(&app, Some(page)).await;
                    });
                }
            }
        })
        .manage(midi::Midi::default())
        .manage(media::Audition::default())
        .manage(media::Handoff::default())
        .invoke_handler(tauri::generate_handler![
            design::make_sound,
            first_frame,
            quit,
            voice::voice_options,
            voice::voice_record,
            voice::voice_stop,
            voice::voice_cancel,
            media::files,
            media::folders,
            media::attachments,
            media::save_file,
            media::preview,
            media::preview_stop,
            media::prepare_midi,
            media::drag_midi,
            session::connect,
            session::disconnect,
            session::session_op,
            session::device_claim,
            session::device_reply,
            terminal::terminal_start,
            terminal::terminal_input,
            terminal::terminal_read,
            terminal::terminal_resize,
            terminal::terminal_stop,
            midi::midi_inputs,
            midi::midi_listen,
            midi::midi_ports,
            midi::midi_play,
            midi::midi_stop,
            midi::midi_panic,
            midi::midi_status,
        ])
        .build(tauri::generate_context!())
        .expect("Kumi desktop")
        .run(move |app, event| match event {
            tauri::RunEvent::ExitRequested { api, code: None, .. } => {
                api.prevent_exit();
                if !quitting.swap(true, Ordering::SeqCst) {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        app.state::<midi::Midi>().shutdown();
                        app.state::<terminal::Terminal>().shutdown();
                        app.state::<voice::Voice>().shutdown().await;
                        close_studio(&app, None).await;
                        app.exit(0);
                    });
                }
            }
            tauri::RunEvent::Exit => app.state::<midi::Midi>().shutdown(),
            _ => {}
        });
}
