//! Live's part as an agent host's setup puts it there (`kumi serve`'s `setup_daw`, C8): Kumi's Remote Script with the
//! bridge it starts, and Kumi Ears in the User Library, which follows the Remote Script's owner (one file in Live's one
//! User Library can't have another). The plan is read from files alone; carrying it out installs as `kumi bridge` does,
//! through the bridge's own lifecycle and from the runtime's own bundle, with Live closed, nothing asked, and Live
//! neither started nor quit. Kumi's extension for Live isn't part of it: the plugin's runtime doesn't use it.
use super::{
    answers::{BundledEars, LiveRunning, PreparedBridge},
    bridge_setup::{self, digest, lifecycle_answer, owner_paths, prepared_artifact, unpack_into, Unfinished},
    folders::{find_bridge_config, read_bridge_server, remote_scripts_dir},
    provider::Ableton,
};
use crate::ears::device::{ears_file, install_ears_bytes, EARS_NAME};
use kumi_common::time::now_ms;
use kumi_daw::{
    component::{folders_made, same_folder, After, ApplyError, ComponentPlan, Part, PartState},
    io::DawIo,
    process::{executable_dir, executable_name},
    provider::{newer, DawProvider},
};
use kumi_library::sources::{dirname, join};
use sha2::{Digest, Sha256};
use std::path::Path;

pub const COMPONENT: &str = "Live Remote Script";
const SCRIPT: &str = "Remote Script";
const EARS: &str = "Kumi Ears";
const FOLDER: &str = "AbletonMcpBridge";
const CLOSED: &str = "Live must be closed while it's installed: Kumi neither quits nor starts it";
const IN_USE: &str =
    "Live is open, and its Remote Script can't change while it runs: save your work, quit Live, then set Kumi up for Live again.";

/// What's on disk for the Kumi home a plan is for, as the plan reads it and as carrying it out reads it again.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    home: String,
    /// The Remote Scripts folder: the installed bridge's receipt's when it's this home's, else Live's (as the env says).
    scripts: String,
    /// The state folder, secret and Remote Scripts folder this home's installed bridge's receipt names (`owner_paths`):
    /// an update writes there, wherever that is (an earlier install's own folder, say).
    owned: Option<(String, String, String)>,
    /// The Remote Scripts folder Live uses now (its preferences', or the env's).
    live_scripts: String,
    /// The bridge's configuration, when Live has Kumi's Remote Script with a reference to one.
    config: Option<String>,
    /// The version of the bridge it starts, when it says one.
    installed: Option<String>,
    /// The Kumi home the configuration belongs to, as [`Ableton::bridge_owner`] tells it.
    owner: Option<String>,
    bundled: String,
    /// Where the runtime's bundle keeps the bridge's tarball (`prepared.json` and the file it names).
    prepared: String,
    artifact: Option<(String, String)>,
    script: PartState,
    /// The User Library the Remote Scripts folder is in, when it's one (a folder named Remote Scripts that's there).
    library: Option<String>,
    ears: PartState,
    /// The Kumi Ears bytes this runtime carries.
    ears_bytes: Vec<u8>,
    /// This Kumi's release version, recorded with the Kumi Ears bytes it writes and compared against recorded copies.
    ears_version: String,
    /// The recorded version of the Kumi Ears on disk when it stays because it's newer or can't be ordered.
    ears_installed: Option<String>,
    /// The SHA-256 of the Kumi Ears currently on disk when readable, so trimming the record never drops it.
    ears_existing_sha: Option<String>,
    /// Where this home records the Kumi Ears it wrote (`<home>/kumi-ears.json`: its path and a short list of
    /// `{sha256, version}` pairs), so a device that differs from this Kumi's is replaced only when this home put it
    /// there at an orderable version no newer than this Kumi's.
    ears_record: String,
    /// Whether a Kumi Ears is there that can't be read: nothing says it's this home's, so it stays.
    ears_unreadable: bool,
}

impl Look {
    fn read(io: &DawIo, home: &Path) -> Result<Look, String> {
        super::live_app::check_live_version(&io.env, io.answers.get())?;
        let bundled = bridge_setup::bundled_bridge_version().ok_or("This Kumi brings no bridge for Live.")?;
        let scripts = remote_scripts_dir(&io.env);
        let config = find_bridge_config(&io.env);
        let server = config.as_deref().and_then(|config| read_bridge_server(config).ok());
        let owner = config.as_deref().and_then(|config| Ableton.bridge_owner(config, &io.env));
        let ours = owner.as_deref().is_some_and(|owner| same_folder(Path::new(owner), home));
        let installed = server.as_ref().and_then(|server| server.version.clone());
        let native = server.as_ref().is_some_and(|server| server.native());
        let package = server.as_ref().and_then(|server| server.package_root());
        let owned = (config.as_deref().zip(package.as_deref()))
            .filter(|_| ours)
            .and_then(|(config, package)| owner_paths(config, package, &home.display().to_string()));
        let live_scripts = scripts.clone();
        let scripts = owned.as_ref().map(|(_, _, scripts)| scripts.clone()).unwrap_or(scripts);
        let script = match (&config, &installed) {
            // A Remote Script with no reference to a bridge says nothing of whose it is: it stays.
            (None, _) if Path::new(&join(&scripts, FOLDER)).exists() => PartState::OtherOwner,
            (None, _) => PartState::Missing,
            (Some(_), _) if !ours => PartState::OtherOwner,
            (Some(_), Some(version)) if native && *version == bundled => PartState::Same,
            (Some(_), Some(version)) if native && newer(version, &bundled) => PartState::Newer,
            (Some(_), _) => PartState::Older,
        };
        let parent = dirname(&scripts);
        let library =
            (Path::new(&scripts).file_name().is_some_and(|name| name == "Remote Scripts") && Path::new(&parent).is_dir()).then_some(parent);
        let (ears_bytes, ears_version) = match io.answers.get::<BundledEars>() {
            Some(ears) => (ears.bytes.clone(), ears.version.clone()),
            None => (ears_file(), kumi_types::version::kumi().to_string()),
        };
        // Kumi Ears follows the Remote Script's owner, and is replaced only when this home's record says this home
        // wrote those exact bytes at an orderable version no newer than this Kumi's: any newer or unorderable copy
        // stays (`Newer`), and any unrecorded or unreadable copy stays (`OtherOwner`).
        let ears_record = join(&home.display().to_string(), EARS_RECORD);
        let found = library.as_deref().map(|library| (ears_path(library), std::fs::read(ears_path(library))));
        let ears_unreadable = matches!(&found, Some((_, Err(error))) if error.kind() != std::io::ErrorKind::NotFound);
        let ears_existing_sha = match &found {
            Some((_, Ok(bytes))) => Some(hex::encode(Sha256::digest(bytes))),
            _ => None,
        };
        let (ears, ears_installed) = match &found {
            Some((_, Ok(bytes))) if *bytes == ears_bytes => (PartState::Same, None),
            Some((path, Ok(bytes))) if script != PartState::OtherOwner => match recorded_ears(&ears_record, path, bytes, &ears_version) {
                RecordedEars::Replaceable => (PartState::Older, None),
                RecordedEars::Keep(version) => (PartState::Newer, version),
                RecordedEars::NotOurs => (PartState::OtherOwner, None),
            },
            Some((_, Ok(_))) => (PartState::OtherOwner, None),
            _ if ears_unreadable => (PartState::OtherOwner, None),
            _ => (PartState::Missing, None),
        };
        let prepared =
            io.answers.get::<PreparedBridge>().map(|prepared| prepared.0.clone()).unwrap_or_else(|| join(&executable_dir(), "bridge"));
        let artifact = prepared_artifact(&prepared);
        let look = Look {
            home: home.display().to_string(),
            scripts,
            owned,
            live_scripts,
            config,
            installed,
            owner,
            bundled,
            prepared,
            artifact,
            script,
            library,
            ears,
            ears_bytes,
            ears_version,
            ears_installed,
            ears_existing_sha,
            ears_record,
            ears_unreadable,
        };
        if look.script_writes() {
            if look.artifact.is_none() {
                return Err(format!(
                    "Kumi's runtime has no copy of Live's bridge to install ({}): set up Kumi's runtime again.",
                    join(&look.prepared, "prepared.json")
                ));
            }
            if !Path::new(&look.scripts).exists() && look.library.is_none() {
                return Err(format!(
                    "Kumi couldn't find Live's User Library (it looked for {}). Open Live once so it makes one.",
                    dirname(&look.scripts)
                ));
            }
        }
        Ok(look)
    }

    /// Whether putting Live's part in writes the Remote Script (and the bridge it starts). Nothing writes when a newer
    /// or unorderable Kumi Ears holds the plan in `Newer`.
    fn script_writes(&self) -> bool {
        matches!(self.script, PartState::Missing | PartState::Older) && self.ears != PartState::Newer
    }

    /// Whether it writes Kumi Ears: only where the Remote Script is this home's, or goes in for it.
    fn ears_writes(&self) -> bool {
        matches!(self.script, PartState::Missing | PartState::Older | PartState::Same)
            && self.library.is_some()
            && matches!(self.ears, PartState::Missing | PartState::Older)
    }

    fn script_path(&self) -> String {
        join(&self.scripts, FOLDER)
    }

    /// The state folder an install or update of the bridge writes (its configuration, secret, receipt and journal): the
    /// receipt's, else the configuration's own folder, else `<home>/bridge/state` for a new one.
    fn state_dir(&self) -> String {
        match (&self.owned, &self.config) {
            (Some((state, _, _)), _) => state.clone(),
            (None, Some(config)) => dirname(config),
            (None, None) => join(&self.home, "bridge/state"),
        }
    }

    fn plan(&self) -> ComponentPlan {
        let (script, bridge) = (self.script_path(), join(&self.home, "bridge"));
        let installed = self.installed.as_deref().unwrap_or("an earlier version");
        let (mut paths, mut effects) = (vec![], vec![]);
        match self.script {
            PartState::Missing if self.script_writes() => {
                if !Path::new(&self.scripts).exists() {
                    effects.push(format!("Make Live's Remote Scripts folder, {}", self.scripts));
                    paths.push(self.scripts.clone());
                } else {
                    paths.push(script.clone());
                }
                effects.push(format!("Install Kumi's Remote Script for Live, {FOLDER} {}, in {script}", self.bundled));
                effects.push(format!(
                    "Keep the bridge it starts ({}), with its settings and a secret only it and Kumi read, in {bridge}",
                    self.bundled
                ));
                effects.push(CLOSED.into());
                paths.push(bridge);
            }
            PartState::Older if self.script_writes() => {
                effects.push(format!(
                    "Update Kumi's Remote Script for Live in {script} from {installed} to {}, with the bridge it starts in {bridge}; the bridge keeps the one it replaces to go back to",
                    self.bundled
                ));
                effects.push(CLOSED.into());
                paths.extend([script.clone(), bridge.clone()]);
            }
            PartState::Newer => effects.push(format!(
                "Kumi's Remote Script in {script} is {installed}, newer than this Kumi's {}: it stays as it is. Update the Kumi plugin (hermes plugins update kumi) to match it, then set Kumi up again",
                self.bundled
            )),
            PartState::OtherOwner => effects.push(match &self.owner {
                Some(owner) => format!("Kumi's Remote Script in {script} belongs to the Kumi at {owner}: it stays as it is"),
                None => format!("The Remote Script in {script} doesn't say which Kumi it belongs to: it stays as it is"),
            }),
            PartState::Missing | PartState::Older | PartState::Same => {}
        }
        if self.script_writes() {
            if self.scripts != self.live_scripts {
                effects.push(format!(
                    "An earlier install put Kumi's Remote Script in {}, not the folder Live uses now ({}): the update goes to {}",
                    self.scripts, self.live_scripts, self.scripts
                ));
            }
            // The bridge's lifecycle writes its configuration, secret, receipt and journal in the state folder, and the
            // configuration where it is: named too when that isn't in this home's bridge folder (an earlier install's).
            let mut others: Vec<String> = vec![self.state_dir()];
            others.extend(self.config.as_deref().map(dirname));
            for folder in others {
                if !paths.iter().any(|path| Path::new(&folder).starts_with(path)) {
                    effects.push(format!("Update the bridge's settings, secret and receipt where this installation keeps them: {folder}"));
                    paths.push(folder);
                }
            }
        }
        let ears = self.library.as_deref().map(ears_path);
        if self.ears_writes() {
            let ears = ears.clone().unwrap_or_default();
            effects.push(match self.ears {
                PartState::Older => format!("Update Kumi Ears, the Max for Live device Kumi listens to a track through, at {ears}"),
                _ => format!("Copy Kumi Ears, the Max for Live device Kumi listens to a track through, to {ears}"),
            });
            effects.push(format!("Note that this Kumi put it there, in {}", self.ears_record));
            paths.extend([ears, self.ears_record.clone()]);
        } else if self.ears == PartState::Newer {
            let ears = ears.clone().unwrap_or_default();
            let current_orderable = parse_version(&self.ears_version).is_some();
            effects.push(match self.ears_installed.as_deref() {
                Some(found) if current_orderable && parse_version(found).is_some() => format!(
                    "Kumi Ears at {ears} is from Kumi {found}, newer than this Kumi's {}: it stays as it is. Update the Kumi plugin (hermes plugins update kumi) to match it, then set Kumi up again",
                    self.ears_version
                ),
                Some(found) => format!(
                    "Kumi Ears at {ears} says it's from Kumi {found}, a version that can't be compared with this Kumi's {}: it stays as it is. To replace it, quit Live, delete that copy if no other Kumi on this computer uses it, then set Kumi up again",
                    self.ears_version
                ),
                None => format!(
                    "Kumi Ears at {ears} doesn't say its version, so it stays as it is. To replace it, quit Live, delete that copy if no other Kumi on this computer uses it, then set Kumi up again"
                ),
            });
        } else if self.ears == PartState::OtherOwner {
            let ears = ears.clone().unwrap_or_default();
            effects.push(match self.ears_unreadable {
                true => format!("Kumi can't read the Kumi Ears at {ears}, so nothing says it's this Kumi's: it stays as it is"),
                false => format!("The Kumi Ears at {ears} isn't one this Kumi put there: it stays as it is"),
            });
        }
        for folder in folders_made(&paths, Path::new(&self.home)) {
            effects.push(format!("Make the folder {folder}: it isn't there yet"));
            paths.push(folder);
        }
        if !paths.is_empty() {
            effects.push(format!(
                "While it works it makes temporary copies beside these (in {}, and in Kumi Ears' folder), each named for what it replaces, and removes them before it's done",
                self.scripts
            ));
        }
        let mut parts = vec![Part { name: SCRIPT, path: script, state: self.script }];
        parts.extend(ears.map(|path| Part { name: EARS, path, state: self.ears }));
        let state = match self.script {
            PartState::OtherOwner | PartState::Newer => self.script,
            _ if self.ears == PartState::Newer => PartState::Newer,
            _ if parts.iter().any(|part| part.state == PartState::Missing) => PartState::Missing,
            _ if parts.iter().any(|part| part.state == PartState::Older) => PartState::Older,
            _ => PartState::Same,
        };
        let version = match state {
            PartState::OtherOwner => self.installed.clone(),
            PartState::Newer if self.script == PartState::Newer => self.installed.clone(),
            PartState::Newer => self.ears_installed.clone(),
            _ => Some(self.bundled.clone()),
        };
        let after = if self.script_writes() && self.script == PartState::Missing { After::ChooseControlSurface } else { After::None };
        ComponentPlan {
            component: COMPONENT,
            version,
            state,
            owner: self.owner.clone(),
            paths,
            effects,
            after,
            parts,
            keep_identity: false,
        }
    }
}

fn ears_path(library: &str) -> String {
    join(library, &format!("Kumi/Audio Effects/{EARS_NAME}.amxd"))
}

/// This home's record of the Kumi Ears it wrote, in the home.
const EARS_RECORD: &str = "kumi-ears.json";
/// How many `{sha256, version}` pairs this home keeps for the device path: enough for updates and interrupted-write
/// recovery without growing without bound.
const MAX_EARS_RECORDS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct EarsEntry {
    sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct EarsRecord {
    path: String,
    written: Vec<EarsEntry>,
}

/// Parses a numeric release version (`major.minor` or `major.minor.patch`, ASCII digits only) for ordering Kumi Ears
/// records. Pre-releases, `"0.0.0-unset"`, `"dev"`, and non-numeric strings return `None` (unorderable).
fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split('.');
    let parse_part = |part: &str| (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse().ok()).flatten();
    let major = parse_part(parts.next()?)?;
    let minor = parse_part(parts.next()?)?;
    let patch = match parts.next() {
        Some(part) => parse_part(part)?,
        None => 0,
    };
    parts.next().is_none().then_some((major, minor, patch))
}

fn parse_ears_record(bytes: &[u8]) -> Option<EarsRecord> {
    let value = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
    let object = value.as_object()?;
    let path = object.get("path")?.as_str()?.to_string();
    let written = if let Some(list) = object.get("written") {
        let items = list.as_array()?;
        items
            .iter()
            .filter_map(|item| {
                let entry = item.as_object()?;
                let sha256 = entry.get("sha256")?.as_str()?.to_string();
                let version = match entry.get("version") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(s)) if s.is_empty() => None,
                    Some(serde_json::Value::String(s)) => Some(s.clone()),
                    Some(other) => Some(other.to_string()),
                };
                Some(EarsEntry { sha256, version })
            })
            .collect()
    } else if let Some(sha256) = object.get("sha256").and_then(serde_json::Value::as_str) {
        // Pre-#1025 single-entry record (`{"path": ..., "sha256": ...}`): proves ownership, carries no version.
        vec![EarsEntry { sha256: sha256.to_string(), version: None }]
    } else {
        return None;
    };
    Some(EarsRecord { path, written })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordedEars {
    /// No entry in `<home>/kumi-ears.json` matches these bytes at this path.
    NotOurs,
    /// This home wrote these bytes, and every matching entry's version can be ordered and isn't newer than this Kumi's.
    Replaceable,
    /// This home wrote these bytes, and a matching entry is newer than this Kumi's or can't be ordered against it.
    Keep(Option<String>),
}

/// Checks whether the record at `record` says this home wrote these `bytes` at `path`, and whether `current_version`
/// may replace them without downgrading.
fn recorded_ears(record: &str, path: &str, bytes: &[u8], current_version: &str) -> RecordedEars {
    let Ok(text) = std::fs::read(record) else { return RecordedEars::NotOurs };
    let Some(parsed) = parse_ears_record(&text) else { return RecordedEars::NotOurs };
    if parsed.path != path {
        return RecordedEars::NotOurs;
    }
    let sha = hex::encode(Sha256::digest(bytes));
    let matches: Vec<&EarsEntry> = parsed.written.iter().filter(|entry| entry.sha256.eq_ignore_ascii_case(&sha)).collect();
    if matches.is_empty() {
        return RecordedEars::NotOurs;
    }
    if let Some(unorderable) = matches.iter().find(|entry| entry.version.as_deref().and_then(parse_version).is_none()) {
        return RecordedEars::Keep(unorderable.version.clone());
    }
    let (highest_parsed, highest_text) = matches
        .iter()
        .filter_map(|entry| {
            let text = entry.version.as_deref()?;
            Some((parse_version(text)?, text))
        })
        .max_by_key(|(parsed, _)| *parsed)
        .expect("all matches checked orderable");
    let Some(current_parsed) = parse_version(current_version) else {
        return RecordedEars::Keep(Some(highest_text.to_string()));
    };
    if highest_parsed > current_parsed {
        RecordedEars::Keep(Some(highest_text.to_string()))
    } else {
        RecordedEars::Replaceable
    }
}

/// Live's part for the Kumi home `home`: see [`DawProvider::component_plan`].
pub fn plan(io: &DawIo, home: &Path) -> Result<ComponentPlan, String> {
    Look::read(io, home).map(|look| look.plan())
}

/// Carries out `plan`, Live's part for `home` as [`plan`] made it just now: see [`DawProvider::component_apply`].
pub async fn apply(io: &DawIo, home: &Path, plan: &ComponentPlan) -> Result<(), ApplyError> {
    let look = Look::read(io, home).map_err(ApplyError::Failed)?;
    if look.plan() != *plan {
        return Err(ApplyError::Changed("What's in Live changed since setup looked: plan the step again.".into()));
    }
    if look.script_writes() {
        if live_running(io).await {
            return Err(ApplyError::InUse(IN_USE.into()));
        }
        put_script(io, &look).await?;
    }
    if look.ears_writes() {
        let library = look.library.as_deref().unwrap_or_default();
        let written = async {
            // Write the provenance record before the device so a failed/obstructed record never leaves an unrecorded
            // device on disk, while keeping previous hashes on record so a failed device write remains recoverable.
            record_ears(&look.ears_record, &ears_path(library), &look.ears_bytes, &look.ears_version, look.ears_existing_sha.as_deref())?;
            // The legacy copy (`Kumi/Kumi Ears.amxd`) stays: nothing says it's this home's.
            install_ears_bytes(library, false, &look.ears_bytes).await
        };
        written.await.map_err(|error| {
            ApplyError::Failed(match look.script_writes() {
                // Each part goes in whole or not at all: the next setup puts in the one that's missing.
                true => {
                    format!("Kumi's Remote Script for Live is in, but Kumi Ears isn't ({error}): set Kumi up for Live again to add it.")
                }
                false => format!("Kumi couldn't put Kumi Ears in your User Library: {error}"),
            })
        })?;
    }
    Ok(())
}

/// Notes that this home is writing `bytes` (at Kumi `version`) to `file`: appends `{sha256, version}` to the short list
/// at `record`, written beside `record` and renamed into place, or not at all.
fn record_ears(record: &str, file: &str, bytes: &[u8], version: &str, keep_sha: Option<&str>) -> std::io::Result<()> {
    let mut written = match std::fs::read(record) {
        Ok(existing) => parse_ears_record(&existing).filter(|parsed| parsed.path == file).map(|parsed| parsed.written).unwrap_or_default(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(error) => return Err(error),
    };
    let sha = hex::encode(Sha256::digest(bytes));
    let mut merged = (!version.is_empty()).then(|| version.to_string());
    written.retain(|entry| {
        if !entry.sha256.eq_ignore_ascii_case(&sha) {
            return true;
        }
        // Keep the higher orderable version if this exact payload was already recorded by a newer runtime.
        if let (Some(new_v), Some(old_v)) = (merged.as_deref().and_then(parse_version), entry.version.as_deref().and_then(parse_version)) {
            if old_v > new_v {
                merged = entry.version.clone();
            }
        }
        false
    });
    written.push(EarsEntry { sha256: sha.clone(), version: merged });
    while written.len() > MAX_EARS_RECORDS {
        let drop_at = written
            .iter()
            .position(|entry| {
                !entry.sha256.eq_ignore_ascii_case(&sha) && keep_sha.is_none_or(|keep| !entry.sha256.eq_ignore_ascii_case(keep))
            })
            .unwrap_or(0);
        written.remove(drop_at);
    }
    let body = serde_json::to_string(&EarsRecord { path: file.to_string(), written })
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    if let Some(folder) = Path::new(record).parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temporary = format!("{record}.{}.{}.tmp", std::process::id(), uuid::Uuid::new_v4());
    let written = std::fs::write(&temporary, body).and_then(|()| std::fs::rename(&temporary, record));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

async fn live_running(io: &DawIo) -> bool {
    match io.answers.get::<LiveRunning>() {
        Some(running) => (running.0)().await,
        None => bridge_setup::is_live_running_on(io.run.clone(), kumi_types::system::platform(), &io.env).await,
    }
}

/// The Remote Script and the bridge it starts, put in as `kumi bridge` puts them (its lifecycle, planned, then applied
/// with Live closed), from the runtime's own bundle: its tarball copied into a new generation of the home's `bridge`
/// folder, checked against the SHA-256 the bundle lists, and unpacked there. A failure leaves nothing of it.
async fn put_script(io: &DawIo, look: &Look) -> Result<(), ApplyError> {
    let failed = |why: String| ApplyError::Failed(why);
    let Some((name, sha)) = look.artifact.clone() else {
        return Err(failed("Kumi's runtime has no copy of Live's bridge to install: set up Kumi's runtime again.".into()));
    };
    if !Path::new(&look.scripts).exists() {
        std::fs::create_dir(&look.scripts).map_err(|error| failed(format!("Kumi couldn't make {}: {error}", look.scripts)))?;
    }
    let folder = join(&look.home, &format!("bridge/{}-{}", look.bundled, now_ms()));
    let mut dirs = std::fs::DirBuilder::new();
    dirs.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dirs.mode(0o700);
    }
    dirs.create(&folder).map_err(|error| failed(format!("Kumi couldn't make {folder}: {error}")))?;
    // Until the lifecycle has put this version in place, nothing refers to its folder.
    let unfinished = Unfinished(Some(folder.clone()));
    let artifact = join(&folder, &name);
    tokio::fs::copy(join(&look.prepared, &name), &artifact)
        .await
        .map_err(|error| failed(format!("Kumi couldn't copy the bridge: {error}")))?;
    if digest(&artifact).ok().as_deref() != Some(sha.as_str()) {
        return Err(failed("Kumi's runtime's copy of Live's bridge is damaged: set up Kumi's runtime again.".into()));
    }
    unpack_into(&folder, &name, ".").map_err(|why| failed(format!("Unpacking the bridge failed: {why}")))?;
    let root = join(&folder, "package");
    // The receipt's own folders when there's one, as the plan named them.
    let (state, secret, scripts) = (look.state_dir(), look.owned.as_ref().map(|(_, secret, _)| secret.clone()), look.scripts.clone());
    let action = if look.config.is_some() { "upgrade" } else { "install" };
    let lifecycle = |apply: bool| {
        let mut args: Vec<String> =
            ["lifecycle", action, "--remote-scripts-dir", scripts.as_str(), "--state-dir", state.as_str(), "--package-root", root.as_str()]
                .map(str::to_string)
                .into();
        if let Some(config) = &look.config {
            args.extend(["--config".into(), config.clone()]);
        }
        if let Some(secret) = &secret {
            args.extend(["--secret".into(), secret.clone()]);
        }
        args.extend(["--artifact".into(), artifact.clone(), "--artifact-sha256".into(), sha.clone()]);
        if apply {
            args.extend(["--apply".into(), "--confirm-live-stopped".into()]);
        }
        (io.run)(join(&root, &executable_name("ableton-mcp-server")), args, None)
    };
    lifecycle_answer(lifecycle(false).await).map_err(|why| failed(format!("The bridge's installer refused: {why}")))?;
    // Live may have opened since the first look: the switch runs with it closed.
    if live_running(io).await {
        return Err(ApplyError::InUse(IN_USE.into()));
    }
    lifecycle_answer(lifecycle(true).await)
        .map_err(|why| failed(format!("The bridge's installer stopped, and put back what was there: {why}")))?;
    unfinished.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::answers::Lives;
    use futures::FutureExt;
    use kumi_daw::process::Ran;
    use kumi_types::system::Env;
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::rc::Rc;

    struct Harness {
        root: tempfile::TempDir,
        home: PathBuf,
        scripts: PathBuf,
        ears: PathBuf,
        record: PathBuf,
        prepared: PathBuf,
    }

    impl Harness {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let home = root.path().join("home");
            let library = root.path().join("User Library");
            let scripts = library.join("Remote Scripts");
            std::fs::create_dir_all(&scripts).unwrap();
            std::fs::create_dir_all(&home).unwrap();
            let prepared = root.path().join("runtime/bridge");
            let package = prepared.join("package");
            std::fs::create_dir_all(&package).unwrap();
            let bundled = bridge_setup::bundled_bridge_version().unwrap();
            std::fs::write(package.join(executable_name("ableton-mcp-server")), b"the bridge\n").unwrap();
            std::fs::write(package.join("package.json"), json!({"version": bundled}).to_string()).unwrap();
            let packed =
                std::process::Command::new("tar").args(["-czf", "bridge.tar.gz", "package"]).current_dir(&prepared).output().unwrap();
            assert!(packed.status.success(), "{packed:?}");
            std::fs::remove_dir_all(&package).unwrap();
            let sha = hex::encode(Sha256::digest(std::fs::read(prepared.join("bridge.tar.gz")).unwrap()));
            std::fs::write(prepared.join("prepared.json"), json!({"artifact": "bridge.tar.gz", "sha256": sha}).to_string()).unwrap();
            Self {
                ears: library.join("Kumi").join("Audio Effects").join(format!("{EARS_NAME}.amxd")),
                record: home.join(EARS_RECORD),
                root,
                home,
                scripts,
                prepared,
            }
        }

        fn install_script(&self, version: &str) {
            let package = self.home.join(format!("bridge/{version}-1/package"));
            std::fs::create_dir_all(&package).unwrap();
            std::fs::write(package.join("package.json"), json!({"version": version}).to_string()).unwrap();
            let server = package.join(executable_name("ableton-mcp-server"));
            std::fs::write(&server, b"the bridge\n").unwrap();
            let state = self.home.join("bridge/state");
            std::fs::create_dir_all(&state).unwrap();
            let config = state.join("bridge-config.json");
            let body = json!({
                "version": 2,
                "server": {"command": server, "args": ["--config", config]},
                "bridge": {"host": "127.0.0.1", "port": 9765}
            });
            std::fs::write(&config, body.to_string()).unwrap();
            let script = self.scripts.join(FOLDER);
            std::fs::create_dir_all(&script).unwrap();
            std::fs::write(script.join("bridge-reference.json"), json!({"config": config}).to_string()).unwrap();
        }

        fn io(&self, bytes: &[u8], version: &str) -> DawIo {
            let env = Env::from([
                ("HOME".into(), self.root.path().display().to_string()),
                ("KUMI_HOME".into(), self.home.display().to_string()),
                ("KUMI_REMOTE_SCRIPTS_DIR".into(), self.scripts.display().to_string()),
            ]);
            let mut io = DawIo::new(env);
            io.answers = io
                .answers
                .with(Lives(Rc::new(Vec::new)))
                .with(PreparedBridge(self.prepared.display().to_string()))
                .with(LiveRunning(Rc::new(|| async { false }.boxed_local())))
                .with(BundledEars { bytes: bytes.to_vec(), version: version.into() });
            io.run = Rc::new(|_program: String, args: Vec<String>, _: Option<String>| {
                let flag = |name: &str| args.iter().position(|arg| arg == name).map(|at| PathBuf::from(&args[at + 1])).unwrap();
                let applied = args.iter().any(|arg| arg == "--apply");
                if applied {
                    let (scripts, state, package) = (flag("--remote-scripts-dir"), flag("--state-dir"), flag("--package-root"));
                    let script = scripts.join(FOLDER);
                    std::fs::create_dir_all(&script).unwrap();
                    std::fs::create_dir_all(&state).unwrap();
                    let config = state.join("bridge-config.json");
                    let server = package.join(executable_name("ableton-mcp-server"));
                    let body = json!({
                        "version": 2,
                        "server": {"command": server, "args": ["--config", config]},
                        "bridge": {"host": "127.0.0.1", "port": 9765}
                    });
                    std::fs::write(&config, body.to_string()).unwrap();
                    std::fs::write(script.join("bridge-reference.json"), json!({"config": config}).to_string()).unwrap();
                }
                let state = if applied { "completed" } else { "planned" };
                let ran = Ran {
                    code: 0,
                    stdout: format!("{}\n", json!({"version": "ableton-mcp-lifecycle/v1", "state": state})),
                    stderr: String::new(),
                };
                async move { ran }.boxed_local()
            });
            io
        }

        async fn run_setup(&self, bytes: &[u8], version: &str) -> Result<ComponentPlan, ApplyError> {
            let io = self.io(bytes, version);
            let planned = plan(&io, &self.home).map_err(ApplyError::Failed)?;
            apply(&io, &self.home, &planned).await?;
            Ok(planned)
        }
    }

    #[test]
    fn parse_version_accepts_release_numbers_and_rejects_unorderable_strings() {
        assert_eq!(parse_version("1.24.81"), Some((1, 24, 81)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("0.0.0"), Some((0, 0, 0)));
        assert!(parse_version("1.10.0") > parse_version("1.9.0"));
        for bad in ["", "dev", "0.0.0-unset", "1", "1.2.3.4", "V1.2.3", "+1.2.3", "1.2.3-rc1", " 1.2.3", "1.2.", ".1.2"] {
            assert_eq!(parse_version(bad), None, "{bad:?} must be unorderable");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn newer_runtime_then_older_runtime_keeps_newer_ears() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let h = Harness::new();
                h.run_setup(b"ears v2", "2.0.0").await.unwrap();
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears v2");

                let older = h.io(b"ears v1", "1.0.0");
                let planned = plan(&older, &h.home).unwrap();
                assert_eq!(planned.state, PartState::Newer);
                assert_eq!(planned.version.as_deref(), Some("2.0.0"));
                assert!(planned.paths.is_empty(), "{planned:?}");
                assert_eq!(planned.after, After::None);
                assert_eq!(planned.parts[0].state, PartState::Same);
                assert_eq!(planned.parts[1].state, PartState::Newer);
                assert!(
                    planned.effects.iter().any(|e| e.contains("2.0.0") && e.contains("1.0.0") && e.contains("hermes plugins update kumi")),
                    "{:?}",
                    planned.effects
                );

                // Even calling apply directly on a Newer plan writes nothing.
                apply(&older, &h.home, &planned).await.unwrap();
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears v2");
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn newer_ears_blocks_missing_and_older_script_plans() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let h = Harness::new();
                h.run_setup(b"ears v2", "2.0.0").await.unwrap();

                // Missing Remote Script, newer Ears on disk: plan stays Newer with empty paths and writes nothing.
                std::fs::remove_dir_all(h.scripts.join(FOLDER)).unwrap();
                let older = h.io(b"ears v1", "1.0.0");
                let planned = plan(&older, &h.home).unwrap();
                assert_eq!(planned.state, PartState::Newer);
                assert_eq!(planned.version.as_deref(), Some("2.0.0"));
                assert!(planned.paths.is_empty(), "{planned:?}");
                assert_eq!(planned.after, After::None);
                assert_eq!(planned.parts[0].state, PartState::Missing);
                assert_eq!(planned.parts[1].state, PartState::Newer);
                apply(&older, &h.home, &planned).await.unwrap();
                assert!(!h.scripts.join(FOLDER).exists());
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears v2");

                // Older Remote Script, newer Ears on disk: still Newer with empty paths.
                h.install_script("0.1.0");
                let planned = plan(&older, &h.home).unwrap();
                assert_eq!(planned.state, PartState::Newer);
                assert_eq!(planned.version.as_deref(), Some("2.0.0"));
                assert!(planned.paths.is_empty(), "{planned:?}");
                assert_eq!(planned.parts[0].state, PartState::Older);
                assert_eq!(planned.parts[1].state, PartState::Newer);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn equal_version_with_different_bytes_replaces_ears() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let h = Harness::new();
                h.run_setup(b"ears 1.5.0 build a", "1.5.0").await.unwrap();

                let same_ver_other_bytes = h.io(b"ears 1.5.0 build b", "1.5.0");
                let planned = plan(&same_ver_other_bytes, &h.home).unwrap();
                assert_eq!(planned.state, PartState::Older);
                assert_eq!(planned.parts[1].state, PartState::Older);
                apply(&same_ver_other_bytes, &h.home, &planned).await.unwrap();
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears 1.5.0 build b");

                let saved: Value = serde_json::from_slice(&std::fs::read(&h.record).unwrap()).unwrap();
                assert_eq!(saved["written"].as_array().unwrap().len(), 2);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unorderable_and_legacy_records_stay_newer_and_rollback_safe() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let h = Harness::new();
                // Dev build installs Ears with an unorderable version.
                h.run_setup(b"ears dev", "dev").await.unwrap();
                let released = h.io(b"ears 1.0.0", "1.0.0");
                let planned = plan(&released, &h.home).unwrap();
                assert_eq!(planned.state, PartState::Newer);
                assert_eq!(planned.version.as_deref(), Some("dev"));
                assert!(planned.paths.is_empty());
                assert!(planned.effects.iter().any(|e| e.contains("can't be compared")), "{:?}", planned.effects);

                // Released runtime installs Ears, then an unset runtime ("0.0.0-unset") plans over it.
                let h2 = Harness::new();
                h2.run_setup(b"ears 1.0.0", "1.0.0").await.unwrap();
                // Rollback check: new record has no top-level "sha256", so an older pre-#1025 reader won't downgrade it.
                let saved: Value = serde_json::from_slice(&std::fs::read(&h2.record).unwrap()).unwrap();
                assert!(saved.get("sha256").is_none(), "no top-level sha256: {saved}");
                assert!(saved["written"].is_array(), "{saved}");

                let unset = h2.io(b"ears other", kumi_types::version::UNSET);
                let planned = plan(&unset, &h2.home).unwrap();
                assert_eq!(planned.state, PartState::Newer);
                assert_eq!(planned.version.as_deref(), Some("1.0.0"));
                assert!(planned.paths.is_empty());
                assert!(planned.effects.iter().any(|e| e.contains("can't be compared")), "{:?}", planned.effects);

                // Legacy pre-#1025 single-entry record (`{"path": ..., "sha256": ...}` without version).
                let h3 = Harness::new();
                h3.install_script(&bridge_setup::bundled_bridge_version().unwrap());
                std::fs::create_dir_all(h3.ears.parent().unwrap()).unwrap();
                std::fs::write(&h3.ears, b"legacy ears").unwrap();
                let sha = hex::encode(Sha256::digest(b"legacy ears"));
                std::fs::write(&h3.record, json!({"path": h3.ears.display().to_string(), "sha256": sha}).to_string()).unwrap();
                // Same bytes -> Same.
                let same = plan(&h3.io(b"legacy ears", "2.0.0"), &h3.home).unwrap();
                assert_eq!(same.state, PartState::Same);
                assert_eq!(same.parts[1].state, PartState::Same);
                // Differing bytes -> owned but unversioned, so stays Newer instead of silently downgrading.
                let diff = plan(&h3.io(b"new ears", "2.0.0"), &h3.home).unwrap();
                assert_eq!(diff.state, PartState::Newer);
                assert_eq!(diff.parts[1].state, PartState::Newer);
                assert_eq!(diff.version, None);
                assert!(diff.paths.is_empty());
                assert!(diff.effects.iter().any(|e| e.contains("doesn't say its version")), "{:?}", diff.effects);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn obstructed_record_fails_before_device_write_and_retry_allows_future_update() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let h = Harness::new();
                h.install_script(&bridge_setup::bundled_bridge_version().unwrap());
                // Obstruct kumi-ears.json with a directory.
                std::fs::create_dir_all(&h.record).unwrap();

                let failed = h.run_setup(b"ears v1", "1.0.0").await;
                assert!(matches!(failed, Err(ApplyError::Failed(_))), "{failed:?}");
                assert!(!h.ears.exists(), "device must not be written when record commit fails");
                assert!(!h.root.path().join("User Library/Kumi").exists(), "User Library/Kumi stays clean");
                let leftovers: Vec<_> =
                    std::fs::read_dir(&h.home).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
                assert!(leftovers.is_empty(), "no temp file left: {leftovers:?}");

                // Clear obstruction and retry: both record and device go in.
                std::fs::remove_dir(&h.record).unwrap();
                let retry = h.run_setup(b"ears v1", "1.0.0").await.unwrap();
                assert_eq!(retry.parts[1].state, PartState::Missing);
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears v1");

                // A later genuine update recognizes v1 from the record and updates to v2.
                let v2_io = h.io(b"ears v2", "2.0.0");
                let update = plan(&v2_io, &h.home).unwrap();
                assert_eq!(update.state, PartState::Older);
                assert_eq!(update.parts[1].state, PartState::Older);
                apply(&v2_io, &h.home, &update).await.unwrap();
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears v2");

                let saved: Value = serde_json::from_slice(&std::fs::read(&h.record).unwrap()).unwrap();
                let entries = saved["written"].as_array().unwrap();
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0]["version"], "1.0.0");
                assert_eq!(entries[1]["version"], "2.0.0");
            })
            .await;
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn failed_device_write_after_record_keeps_previous_hash_recoverable() {
        use std::os::unix::fs::PermissionsExt;
        tokio::task::LocalSet::new()
            .run_until(async {
                let h = Harness::new();
                h.run_setup(b"ears v1", "1.0.0").await.unwrap();

                let folder = h.ears.parent().unwrap();
                std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
                if std::fs::write(folder.join(".probe"), b"x").is_ok() {
                    let _ = std::fs::remove_file(folder.join(".probe"));
                    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
                    return;
                }

                // Updating to v2 writes the record (keeping v1 alongside v2), then fails writing the device.
                let failed = h.run_setup(b"ears v2", "2.0.0").await;
                std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
                assert!(matches!(failed, Err(ApplyError::Failed(_))), "{failed:?}");
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears v1", "previous device stayed intact");

                // Retrying v2 still recognizes v1 from the list and updates cleanly.
                let v2_io = h.io(b"ears v2", "2.0.0");
                let retry_plan = plan(&v2_io, &h.home).unwrap();
                assert_eq!(retry_plan.state, PartState::Older);
                assert_eq!(retry_plan.parts[1].state, PartState::Older);
                apply(&v2_io, &h.home, &retry_plan).await.unwrap();
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"ears v2");
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn corrupted_unreadable_duplicate_and_bounded_records() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let h = Harness::new();
                h.install_script(&bridge_setup::bundled_bridge_version().unwrap());

                // Corrupted record + existing differing Ears -> OtherOwner, untouched.
                std::fs::create_dir_all(h.ears.parent().unwrap()).unwrap();
                std::fs::write(&h.ears, b"existing ears").unwrap();
                std::fs::write(&h.record, b"{not valid json").unwrap();
                let planned = plan(&h.io(b"new ears", "2.0.0"), &h.home).unwrap();
                assert_eq!(planned.parts[1].state, PartState::OtherOwner);
                assert!(planned.paths.is_empty());

                // Corrupted record + missing Ears -> recovers by writing a fresh valid record and device.
                std::fs::remove_file(&h.ears).unwrap();
                h.run_setup(b"fresh v1", "1.0.0").await.unwrap();
                assert_eq!(std::fs::read(&h.ears).unwrap(), b"fresh v1");

                // Duplicate SHA entries with conflicting versions: higher/unorderable wins.
                let sha = hex::encode(Sha256::digest(b"fresh v1"));
                let dup = json!({
                    "path": h.ears.display().to_string(),
                    "written": [
                        {"sha256": sha, "version": "1.0.0"},
                        {"sha256": sha, "version": "3.0.0"}
                    ]
                });
                std::fs::write(&h.record, dup.to_string()).unwrap();
                let planned = plan(&h.io(b"ears v2", "2.0.0"), &h.home).unwrap();
                assert_eq!(planned.state, PartState::Newer);
                assert_eq!(planned.version.as_deref(), Some("3.0.0"));

                // Record list stays bounded at MAX_EARS_RECORDS while preserving the currently installed hash.
                let h_cap = Harness::new();
                h_cap.run_setup(b"ears-0", "1.0.0").await.unwrap();
                let kept_sha = hex::encode(Sha256::digest(b"ears-0"));
                for i in 1..=(MAX_EARS_RECORDS + 4) {
                    let payload = format!("ears-{i}");
                    let ver = format!("1.0.{i}");
                    record_ears(
                        &h_cap.record.display().to_string(),
                        &h_cap.ears.display().to_string(),
                        payload.as_bytes(),
                        &ver,
                        Some(&kept_sha),
                    )
                    .unwrap();
                }
                let saved: Value = serde_json::from_slice(&std::fs::read(&h_cap.record).unwrap()).unwrap();
                let entries = saved["written"].as_array().unwrap();
                assert_eq!(entries.len(), MAX_EARS_RECORDS);
                assert!(entries.iter().any(|e| e["sha256"] == kept_sha), "on-disk hash was evicted: {entries:?}");

                // Unreadable record + missing Ears -> fails before writing Ears (unix non-root).
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let h_unr = Harness::new();
                    h_unr.install_script(&bridge_setup::bundled_bridge_version().unwrap());
                    std::fs::write(&h_unr.record, b"{}").unwrap();
                    std::fs::set_permissions(&h_unr.record, std::fs::Permissions::from_mode(0o000)).unwrap();
                    if std::fs::read(&h_unr.record).is_err() {
                        let failed = h_unr.run_setup(b"ears v1", "1.0.0").await;
                        std::fs::set_permissions(&h_unr.record, std::fs::Permissions::from_mode(0o644)).unwrap();
                        assert!(matches!(failed, Err(ApplyError::Failed(_))), "{failed:?}");
                        assert!(!h_unr.ears.exists(), "device must not be written when record is unreadable");
                    } else {
                        std::fs::set_permissions(&h_unr.record, std::fs::Permissions::from_mode(0o644)).unwrap();
                    }
                }
            })
            .await;
    }
}
