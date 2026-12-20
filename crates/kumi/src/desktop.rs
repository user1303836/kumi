//! An in-process session for a trusted native front end. The host owns its event loop. Kumi owns
//! the session thread and its runtime. No terminal, signal handlers, updater or setup wizard.
//!
//! Call [open] once per process at a time. Route window commands and [Session::recv] through the
//! same async task, e.g. with select. Keep reading even when the window is hidden. After [Update::Hello],
//! post [op::Start] and wait for its numbered reply before posting the first [op::Submit]. Keep
//! dispatching events while an answer streams so [op::Cancel] can interrupt it. A snapshot precedes
//! the event or reply that changed it. On quit or DAW switch, call [Session::close] and keep
//! reading until [Update::Ended]. A fatal error ends the stream and invalidates pending requests.
//!
//! Bundle the Kumi worker executable and MCP servers alongside the host as in a Kumi installation.
//! Use the process environment for a production session. Kumi reads settings and credentials on
//! its worker and the DAW must already have a bridge configured. Keep commands and results private
//! to the trusted host. They can include credentials and access to local files.
use crate::{
    config::{load_inference_config, load_settings_file, read_settings},
    session::{add_credentials, build_session, secrets, Recipe},
};
use futures::FutureExt;
use kumi_daw::io::Answers;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

pub use kumi_agent::core::{
    contracts::{KernelEvent, SessionEvent, TurnState},
    device::DeviceHost,
    protocol::{op, Capabilities, Op, Reply},
    threaded::{Back as Update, NativeSession as Session, Snapshot},
};
pub use kumi_types::{
    daw::DawId,
    errors::RuntimeError,
    system::{process_env, Env},
};

#[derive(Debug, Clone, Copy)]
pub enum Target {
    /// Without a DAW. The device-enabled desktop keeps chats and runs the library learner.
    /// Plain open() continues to omit both.
    Chat,
    /// Use the configured integration, FOCUS, kept conversations and background learners.
    Daw(DawId),
}

// The tools directory and download notices belong to one session process-wide. Hold the lease
// on the worker through shutdown, including if the window goes away before startup finishes.
static ACTIVE: AtomicBool = AtomicBool::new(false);
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

/// Start asynchronously. Configuration errors arrive as [Update::Fatal] on the same stream.
pub fn open(target: Target, env: Env) -> Result<Session, RuntimeError> {
    open_session(target, env, None)
}

/// As [open], with a trusted host for the foreground conversation's desktop device.
/// Keep the same host for the session lifetime. Calls and context updates originate on the session thread.
pub fn open_with_device(target: Target, env: Env, device: Arc<dyn DeviceHost>) -> Result<Session, RuntimeError> {
    open_session(target, env, Some(device))
}

fn open_session(target: Target, env: Env, device: Option<Arc<dyn DeviceHost>>) -> Result<Session, RuntimeError> {
    if ACTIVE.swap(true, Ordering::Acquire) {
        return Err(RuntimeError::plain("Close the current desktop session before opening another."));
    }
    let lease = Lease;
    kumi_types::version::set(crate::KUMI_VERSION);
    Session::open(
        Box::new(move |emit| {
            async move {
                let (daw, bridge) = match target {
                    Target::Chat => (DawId::Ableton, None),
                    Target::Daw(id) => {
                        let provider = crate::daw::provider(id).ok_or_else(|| RuntimeError::plain("Unknown DAW"))?;
                        let path = provider.bridge_config(&env).ok_or_else(|| {
                            RuntimeError::plain(format!("Set up Kumi's bridge for {} before connecting.", provider.profile().words.app))
                        })?;
                        (id, Some(path))
                    }
                };
                let inference = load_inference_config(&env)?;
                let settings_file = load_settings_file(&env)?;
                let settings = read_settings(&settings_file);
                let mut secrets = secrets(&env);
                add_credentials(&inference, &mut secrets).await;
                let studio = device.is_some() || bridge.is_some();
                let recipe = Recipe {
                    device,
                    daw,
                    env,
                    inference,
                    settings_file,
                    settings,
                    secrets,
                    keeps: studio,
                    taken_up: None,
                    learn: studio,
                    full_screen: true,
                    progress_updates: false,
                    absent_words: None,
                    bridge: Arc::new(Mutex::new(bridge)),
                };
                let (built, notice) = build_session(recipe, Answers::default(), emit.clone()).await?;
                for message in [notice, kumi_ai::auth::store::unprotected_notice()].into_iter().flatten() {
                    emit(SessionEvent::Notice { message });
                }
                Ok(built)
            }
            .boxed_local()
        }),
        lease,
    )
}
