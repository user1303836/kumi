pub mod action_execution;
pub mod actions;
pub mod app;
pub mod arrange;
pub mod audition;
pub mod bridge_version;
pub mod catalog;
pub mod change_context;
pub mod changes;
pub mod command_tools;
mod concurrent;
pub mod connection;
pub mod context;
pub mod cuts;
pub mod devices;
pub mod display;
pub mod ears;
pub mod execution_services;
pub mod fast;
pub mod focus;
pub mod fold;
pub mod hands;
pub mod history;
mod inference;
pub mod instant;
pub mod integration;
pub mod judge_tool;
pub use integration::create_ableton_integration;
pub mod pins;
pub mod references;
pub mod remember;
pub mod views;
pub mod watch;
pub use inference::create_inference_only_integration;
pub mod library;
pub mod live_command;
pub mod live_set;
pub mod manual;
pub mod modulation;
pub mod more_changes;
pub mod mutations;
pub mod notes;
pub mod observation;
pub mod options;
pub mod parameters;
pub mod plugin_presets;
pub use options::AbletonOptions;
pub mod plan_execution;
pub mod plan_stream;
pub mod plugin_steps;
pub mod plugin_tool;
pub mod presentation;
pub mod project;
pub mod samples;
pub mod set_model;
pub mod snapshots;
mod study;
pub mod track_ids;
pub mod undo_guard;
pub mod variations;
pub mod waves;
pub mod willington;

/// The host-authorized bridge surface, ordered as in the source integration.
pub static BRIDGE_TOOLS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
    let data: serde_json::Value = serde_json::from_str(include_str!("assets/changes.json")).unwrap();
    let mut seen = std::collections::HashSet::new();
    kumi_agent::mcp::allowed_tools::MODEL_TOOLS
        .iter()
        .copied()
        .chain(data["hostTools"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str))
        .chain([
            "live_project_info",
            "live_project_snapshot_export",
            "live_project_snapshot_diff",
            "live_project_backup_preview",
            "live_project_backup_apply",
            "live_run_python",
            // A line in Live's status bar for a producer away from Kumi's window (never the modal form).
            "live_message",
            // A saved Set's project id, kept inside the Set (`project::PROJECT_KEY`).
            "live_data_read",
            "live_data_preview",
            "live_data_apply",
        ])
        .filter(|name| seen.insert((*name).to_owned()))
        .map(str::to_owned)
        .collect()
});

pub mod rendering;
