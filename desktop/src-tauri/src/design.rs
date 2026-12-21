//! Offline sound design from the active session’s visible library.
//! Inputs are resolved here. The renderer cannot specify an output path.
use crate::session::Studio;
use kumi_agent::core::design;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, path::PathBuf};
use tauri::State;
use tokio::sync::Semaphore;

static RENDER: Semaphore = Semaphore::const_new(1);

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Selection {
    Map(Vec<String>),
    Palette(Vec<String>),
}

#[tauri::command]
pub async fn make_sound(
    studio: State<'_, Studio>,
    generation: u64,
    source: Selection,
    way: String,
    at: Option<f64>,
    bpm: Option<f64>,
) -> Result<Value, String> {
    let _permit = RENDER.try_acquire().map_err(|_| "A sound is already being made.")?;
    let media = studio.media(generation).await?;
    let count = match &source {
        Selection::Map(ids) | Selection::Palette(ids) => ids.len(),
    };
    if !(2..=16).contains(&count) {
        return Err("Choose 2 to 16 sounds.".into());
    }
    let files = match source {
        Selection::Map(ids) => {
            let page = media.page()?;
            let sounds = page.gathered(&ids);
            if sounds.len() != count || sounds.iter().any(|item| item.song) {
                return Err("Choose sounds on the current map.".into());
            }
            sounds.into_iter().map(|item| item.path).collect::<Vec<_>>()
        }
        Selection::Palette(paths) => {
            if !paths.iter().all(|file| media.design_source(file)) {
                return Err("Refresh the palette and choose its current sounds.".into());
            }
            paths
        }
    };
    if files.iter().collect::<HashSet<_>>().len() != count {
        return Err("Choose distinct sounds.".into());
    }
    let folder = PathBuf::from(kumi::config::kumi_dir(&kumi::desktop::process_env())).join("audio").join("design");
    let made = render(files, way, at, bpm, folder).await?;
    let path = made.path.to_string_lossy().into_owned();
    media.remember_made(path.clone());
    Ok(json!({"path":path,"recipe":made.answer.recipe,"duration":made.answer.duration}))
}

async fn render(files: Vec<String>, way: String, at: Option<f64>, bpm: Option<f64>, folder: PathBuf) -> Result<design::Made, String> {
    let (op, mode) = match way.as_str() {
        "blend" | "attack" | "resonate" | "modulate" => ("cross", Some(way.as_str())),
        "texture" | "loop" | "smear" => ("fuse", Some(way.as_str())),
        "stack" | "grow" => (way.as_str(), None),
        _ => return Err("Choose a sound design method.".into()),
    };
    let mut request = design::request(
        serde_json::from_value(json!(op)).map_err(|e| e.to_string())?,
        serde_json::from_value(json!(mode)).map_err(|e| e.to_string())?,
        &files,
        None,
        Default::default(),
    );
    if way == "grow" {
        request.options.at = at;
    } else if way == "loop" {
        request.options.bpm = bpm;
    }
    tauri::async_runtime::spawn_blocking(move || {
        tokio::runtime::Handle::current().block_on(design::make(request, &folder, &Default::default()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
#[tokio::test]
async fn renders_two_selected_wavs_and_keeps_source_files_intact() {
    let folder = std::env::temp_dir().join(format!("kumi-design-preview-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let mut files = Vec::new();
    for frequency in [220, 330] {
        let samples = (0..24000).map(|i| (std::f32::consts::TAU * frequency as f32 * i as f32 / 48000.).sin() * 0.25).collect();
        let path = folder.join(format!("tone{frequency}.wav"));
        std::fs::write(&path, kumi_media::audio::decode::float_wav(&[samples], 48000)).unwrap();
        files.push(path.to_string_lossy().into_owned());
    }
    let source = std::fs::read(&files[0]).unwrap();
    for (method, at) in [("stack", None), ("grow", Some(0.51))] {
        let result = render(files.clone(), method.into(), at, None, folder.clone()).await.unwrap();
        assert!(result.answer.duration > 0.);
        assert!(std::fs::read(result.path).unwrap().starts_with(b"RIFF"));
    }
    assert_eq!(std::fs::read(&files[0]).unwrap(), source);
    std::fs::remove_dir_all(&folder).unwrap();
}
