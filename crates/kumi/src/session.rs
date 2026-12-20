//! The production session shared by the terminal and native front ends. Build and close on the session thread.
use crate::{
    awake::KeepAwake,
    config::*,
    history::log_redactor,
    models::{create_model_control, ModelControlOptions},
};
use async_trait::async_trait;
use futures::{future::LocalBoxFuture, FutureExt};
use kumi_agent::{
    core::{
        context::IntegrationContext,
        contracts::*,
        file_sync::FileSync,
        jobs::{create_job_store, DEFAULT_MAX_JOBS, WORKER_STEPS},
        memory::MemoryStoreOptions,
        protocol::InProcess,
        session::{JobsOptions, VideoDirectories},
        session_log::SessionLog,
        store_backed::{SqliteMemoryStore, SqlitePlaybookStore, SqliteTechniqueStore},
        store_client::StoreClient,
        threaded::Built,
    },
    *,
};
use kumi_ai::auth::store::{open_credential_store, Credential, CredentialStore};
use kumi_common::abort::Signal;
use kumi_daw::{
    io::Answers,
    provider::{DawSession, WatchWords},
};
use kumi_library::{create_library, LibraryOptions};
use kumi_listening::slots;
use kumi_media::programs::{configure_programs, ProgramDefaults};
use kumi_types::{
    errors::{KumiError, RuntimeError, SetupFailure},
    system::Env,
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
};

/// Environment and model server keys to redact from diagnostics and kept conversations.
pub(crate) fn secrets(env: &Env) -> Vec<String> {
    let mut secrets: Vec<_> =
        crate::report::KEY_VARIABLES.into_iter().filter_map(|s| env.get(s).filter(|s| !s.is_empty()).cloned()).collect();
    if let Ok(file) = load_settings_file(env) {
        secrets.extend(read_settings(&file).model_servers.into_iter().filter_map(|server| server.api_key.filter(|s| !s.is_empty())));
    }
    secrets
}

pub(crate) async fn add_credentials(inference: &InferenceConfig, secrets: &mut Vec<String>) {
    let store = Rc::new(open_credential_store(&inference.auth_file));
    for credential in store.list().await.unwrap_or_default().values() {
        match credential {
            Credential::Oauth(c) => {
                secrets.push(c.access.clone());
                secrets.push(c.refresh.clone());
            }
            Credential::ApiKey { key } => secrets.push(key.clone()),
        }
    }
}

struct UnavailableKernel {
    error: RuntimeError,
    checkpoint: Option<KernelCheckpoint>,
}
#[async_trait(?Send)]
impl Kernel for UnavailableKernel {
    async fn run(&self, _: &str, _: Signal, _: KernelEmit) -> Result<TurnResult, RuntimeError> {
        Err(self.error.clone())
    }
    async fn close(&self) {}
    fn has_checkpoint(&self) -> bool {
        self.checkpoint.is_some()
    }
    fn checkpoint(&self) -> Result<KernelCheckpoint, RuntimeError> {
        self.checkpoint.clone().ok_or_else(|| RuntimeError::plain("No checkpoint"))
    }
}
/// How the watch for Live paces itself: a look at Live's port every `look_ms`, and while it answers
/// but the session isn't connected, a reconnect at once and then every `retry_ms`, at most `tries`
/// times until it stops answering (then the count starts again). It ends after `looks` (quick ones aside). A Live
/// that's open but not answering yet gets `hold_ms` before Kumi says how to make it answer.
///
/// For `quick_for_ms` from when the DAW is seen open (as the watch starts, or opening later among several DAWs) or its
/// port begins to answer (a Live opened after Kumi), a look comes every `quick_ms`, and a reconnect that failed is tried
/// again after `look_ms`, without counting against `tries`: the port opens as Live's Remote Script starts, about a
/// second before Live answers through it. A look is a connect to that port on this computer, which sends nothing: a
/// Remote Script not listening yet refuses it, and one listening drops it at once.
///
/// Why the DAW couldn't start Kumi's bridge is looked for every `look_ms` all the while: it's said once it has been seen
/// a while, and a Live just opened may not have logged its own start yet, its log still ending with the start before.
pub(crate) struct Pace {
    pub look_ms: u64,
    pub quick_ms: u64,
    pub quick_for_ms: u64,
    pub retry_ms: u64,
    pub tries: u32,
    pub looks: u32,
    pub hold_ms: u64,
}
const PACE: Pace = Pace { look_ms: 2_000, quick_ms: 250, quick_for_ms: 60_000, retry_ms: 20_000, tries: 10, looks: 1_800, hold_ms: 15_000 };

/// What the watch says while the DAW isn't open and the producer works in several DAWs here (which to open), and
/// whether this one is open now, from a listing made off the screen's thread.
pub(crate) struct Absent {
    pub words: Rc<str>,
    pub opened: Rc<dyn Fn() -> LocalBoxFuture<'static, bool>>,
}

/// Live answers once it's open with AbletonMcpBridge chosen as a Control Surface: then the session
/// reconnects by itself. Live can accept connections before it's ready (a dialog open, a Set still
/// loading), so a failed reconnect is tried again while it answers. Watching ends once connected,
/// after an hour, or when the session has gone.
///
/// A Live that isn't open is told at once. One that's open is most likely still starting (first-run
/// setup has just opened it, say), so Kumi says it's waiting for it, and how to make it answer only if
/// it hasn't connected within `hold_ms` (AbletonMcpBridge not chosen as a Control Surface, say).
///
/// With `absent` (the producer works in several DAWs here), a DAW that isn't open gets those words instead, which say
/// to open one of them: Kumi follows the producer to the one they open. This one opening later is said as it starts,
/// and the hold runs from then.
///
/// When the open DAW couldn't start Kumi's bridge (`failure`: Live's log says why, with AbletonMcpBridge chosen), that
/// is said in place of how to make it answer, at the look it's found: each reason once, and a new one when it changes.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn connect_when_daw_answers<F, A, O, B, W, R, S>(
    answers: F,
    live_open: O,
    failure: W,
    words: WatchWords,
    absent: Option<Absent>,
    controller: Rc<RefCell<Option<Weak<S>>>>,
    emit: Rc<dyn Fn(SessionEvent)>,
    watching: Rc<Cell<bool>>,
    told: bool,
    pace: Pace,
) where
    F: Fn() -> A,
    A: std::future::Future<Output = bool>,
    O: FnOnce() -> B,
    B: std::future::Future<Output = bool>,
    W: Fn() -> R,
    R: std::future::Future<Output = Option<String>>,
    S: Reconnect + ?Sized,
{
    // Deadlines and sleeps must advance on the same clock, including in paused tests.
    use tokio::time::Instant;
    let mut began = Some(Instant::now());
    let open = live_open().await;
    let absent = absent.filter(|_| !told && !open);
    // Told what to do already (restart Live, when it runs another version of the bridge): nothing more to say until
    // it connects.
    let mut said = told || (!open && absent.is_none());
    if !told {
        let message = match &absent {
            Some(absent) => {
                began = None;
                absent.words.to_string()
            }
            None => if said { words.unreachable } else { words.starting }.into(),
        };
        emit(SessionEvent::Notice { message });
    }
    let mut tries = 0;
    let mut next: Option<Instant> = Some(Instant::now());
    let mut failure_said: Option<String> = None;
    // When a failed start is next looked for: at the usual pace, quick looks or not.
    let mut next_failure = Instant::now();
    // When the DAW was seen open, or its port began to answer: looks come quickly for a while from then.
    let mut seen_open = open.then(Instant::now);
    let quick_since = |seen: Option<Instant>| seen.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(pace.quick_for_ms));
    // (None until the first look: a port answering then is no Live starting, and a failure that persists there, a
    // restart told or a stale secret, gets no quick tries)
    let (mut looks, mut was_answering) = (0, None::<bool>);
    while looks < pace.looks {
        if !quick_since(seen_open) {
            looks += 1;
        }
        let Some(session) = controller.borrow().as_ref().and_then(Weak::upgrade) else { break };
        if session.connected() {
            break;
        }
        if let Some(absent) = absent.as_ref().filter(|_| began.is_none()) {
            if (absent.opened)().await {
                began = Some(Instant::now());
                seen_open = began;
                emit(SessionEvent::Notice { message: words.starting.into() });
            }
        }
        if Instant::now() >= next_failure {
            next_failure = Instant::now() + std::time::Duration::from_millis(pace.look_ms);
            if let Some(failure) = failure().await.filter(|failure| failure_said.as_ref() != Some(failure)) {
                said = true;
                emit(SessionEvent::Notice { message: failure.clone() });
                failure_said = Some(failure);
            }
        }
        if !said && began.is_some_and(|at| at.elapsed() >= std::time::Duration::from_millis(pace.hold_ms)) {
            said = true;
            emit(SessionEvent::Notice { message: words.unreachable.into() });
        }
        let answering = answers().await;
        // Its port answering now and not before: Live is starting its Remote Script (opened after Kumi, say).
        if answering && was_answering == Some(false) {
            seen_open = Some(Instant::now());
        }
        was_answering = Some(answering);
        let quick = quick_since(seen_open);
        if answering {
            if (quick || tries < pace.tries) && next.is_some_and(|at| Instant::now() >= at) {
                // A quick try doesn't count against the tries: a Live that takes a while to answer after its port
                // opens would otherwise use them all up within the minute.
                if !quick {
                    tries += 1;
                }
                // A turn under way makes this fail; it's tried again later.
                if session.reconnect().await.is_ok() && session.connected() {
                    emit(SessionEvent::Notice { message: words.answered.into() });
                    break;
                }
                let retry = if quick { pace.look_ms } else { pace.retry_ms };
                next = Some(Instant::now() + std::time::Duration::from_millis(retry));
            }
        } else {
            tries = 0;
            next = Some(Instant::now());
        }
        drop(session);
        tokio::time::sleep(std::time::Duration::from_millis(if quick { pace.quick_ms } else { pace.look_ms })).await;
    }
    watching.set(false);
}
/// The session as the watch for the DAW reaches it: whether it's connected, and to connect it again.
#[async_trait(?Send)]
pub(crate) trait Reconnect {
    fn connected(&self) -> bool;
    async fn reconnect(&self) -> Result<(), RuntimeError>;
}

#[async_trait(?Send)]
impl Reconnect for Session {
    fn connected(&self) -> bool {
        self.status().connection == ConnectionState::Connected
    }
    async fn reconnect(&self) -> Result<(), RuntimeError> {
        Session::reconnect(self).await
    }
}

/// What the session is built from where it lives (a thread of its own, or this one in plain mode): only what can cross
/// between threads. A test's stand-ins (`Answers`) reach a session built in this thread alone.
pub(crate) struct Recipe {
    pub device: Option<Arc<dyn kumi_agent::core::device::DeviceHost>>,
    pub daw: kumi_types::daw::DawId,
    pub env: Env,
    pub inference: InferenceConfig,
    pub settings_file: String,
    pub settings: Settings,
    /// Each Set's conversations are kept: while a DAW may come in this session, or when one was asked for.
    pub keeps: bool,
    /// The conversation carried on, by its place and id.
    pub taken_up: Option<(String, String)>,
    /// What never reaches the conversation's log (keys and tokens).
    pub secrets: Vec<String>,
    /// Start the background learners, or just read what has already been learned.
    pub learn: bool,
    pub full_screen: bool,
    /// The interactive terminal can show updates between steps of an answer.
    pub progress_updates: bool,
    /// What the watch for the DAW says while it isn't open, when the producer works in several DAWs here.
    pub absent_words: Option<String>,
    /// Where the session finds the DAW's bridge: first-run setup sets it once the bridge is in place.
    pub bridge: Arc<Mutex<Option<String>>>,
}

/// The session, built where it lives from `recipe` (and a test's `answers`), what it says going to `emit`: its stores,
/// its models, the producer's library and music, the DAW's integration, and what it does as it ends. Also what its
/// database said as it opened, for the start's notice.
pub(crate) async fn build_session(
    recipe: Recipe,
    answers: Answers,
    emit: Rc<dyn Fn(SessionEvent)>,
) -> Result<(Built, Option<String>), RuntimeError> {
    let Recipe {
        daw,
        env,
        inference,
        settings_file,
        settings,
        keeps,
        taken_up,
        secrets,
        learn,
        full_screen,
        progress_updates,
        absent_words,
        bridge,
        device,
    } = recipe;
    // This thread works with the DAW too.
    crate::daw::work_with(daw);
    let provider = crate::daw::provider(daw).expect("a chosen DAW is registered");
    let store = Rc::new(open_credential_store(&inference.auth_file));
    // The computer stays awake while Kumi works, whichever front end shows it.
    let awake = Rc::new(KeepAwake::system(settings.keep_awake != Some(false)));
    let emit: Rc<dyn Fn(SessionEvent)> = Rc::new(move |event| {
        awake.follow(&event);
        emit(event)
    });
    let projects_dir = load_projects_dir(&env)?;
    // Each Set's kept conversations, while Live may come in this session, or when the producer asked for one (then they
    // go on saving where they're kept, Live or not).
    let keep_days = settings.conversations.as_ref().and_then(|c| c.keep_days);
    let conversations = keeps
        .then(|| kumi_agent::core::conversations::create_conversation_store_in(&projects_dir, keep_days, crate::daw::registry::places()));
    // Each kept conversation's log, beside it: every event the screen gets passes it first, the session's and the DAW's
    // alike, with keys taken out of the words as the input history takes them out.
    let log = conversations
        .as_ref()
        .map(|_| SessionLog::new(&projects_dir, crate::daw::registry::places(), Rc::new(log_redactor(secrets.clone()))));
    let emit = match &log {
        Some(log) => SessionLog::tee(log, emit),
        None => emit,
    };
    let tools_dir = load_tools_dir(&env)?;
    // The producer's own music, learned from the folders they agreed to (none: not learned).
    let music = {
        let mut options = kumi_listening::music::learning::MusicOptions::new(
            load_music_dir(&env)?.into(),
            settings.music_folders.clone(),
            crate::daw::registry::libraries(),
        );
        // The references taste makes from their songs, which forgetting their music deletes too.
        options.references = Some(load_references_dir(&env)?.into());
        options.library_folders = settings.library_folders.clone();
        options.offered = settings.music_offered == Some(true);
        // The producer's answer, kept in settings.json beside the rest of their settings: what this Kumi changed, applied
        // to the file as it is now (another Kumi may have changed it since).
        let file = settings_file.clone();
        let before = RefCell::new(settings.music_folders.clone());
        options.save = Some(Rc::new(move |folders: Option<&[String]>, offered: bool| {
            crate::config::write_music_settings(&file, folders, before.borrow().as_deref(), offered).map_err(|error| error.to_string())?;
            *before.borrow_mut() = folders.map(<[String]>::to_vec);
            Ok(())
        }));
        let file = settings_file.clone();
        options.offered_since = Some(Rc::new(move || crate::config::music_offered(&file)));
        kumi_listening::music::learning::create_music(options)
    };
    let library = create_library(LibraryOptions {
        daws: crate::daw::registry::libraries(),
        dir: load_library_dir(&env)?,
        folders: Some(settings.library_folders),
        projects_dir: Some(projects_dir.clone()),
        ..Default::default()
    });
    // The session itself, for its own callbacks and the watch for the DAW: set once it's made, below.
    let controller: Rc<RefCell<Option<Weak<Session>>>> = Rc::new(RefCell::new(None));
    let listener_store = store.clone();
    // Which model does each listening job: /slots shows, swaps and takes back.
    let slots_file = slots::file_in(std::path::Path::new(&crate::config::kumi_dir(&env)));
    let slots_context = Rc::new(slots::SlotsContext {
        file: slots_file.clone(),
        store: store.clone(),
        env: env.clone(),
        profile: Some(provider.profile()),
    });
    // Measured references: the reference tool keeps them, the judge works toward them by name.
    let references = Rc::new(kumi_listening::references::store::ReferenceStore::new(load_references_dir(&env)?));
    let models = Rc::new(create_model_control(ModelControlOptions {
        store,
        settings_file: settings_file.clone(),
        env: env.clone(),
        changed: {
            let controller = controller.clone();
            Rc::new(move || {
                let controller = controller.borrow().as_ref().and_then(Weak::upgrade);
                async move {
                    if let Some(controller) = controller {
                        controller.reconfigure().await?;
                    }
                    Ok(())
                }
                .boxed_local()
            })
        },
        say: Some({
            let emit = emit.clone();
            Rc::new(move |message| emit(SessionEvent::Notice { message }))
        }),
        fetch: None,
        installed: None,
        // The providers' lists, kept beside models.dev's catalog: a start reads them at once.
        lists: Some(crate::model_lists::KeptLists::new(
            std::path::Path::new(&crate::config::kumi_dir(&env)).join("cache").join("model-lists.json"),
        )),
    }));
    // models.dev's catalog of models: the copy Kumi kept, then a newer one at most once a day, never in the way (a slow
    // answer ends with the session, so Kumi's exit doesn't wait on it).
    let catalog = tokio::task::spawn_local(kumi_ai::providers::catalog::refresh(kumi_ai::providers::catalog::RefreshOptions {
        cache: std::path::Path::new(&crate::config::kumi_dir(&env)).join("cache").join("models-catalog.json"),
        fetch: kumi_ai::http::default_fetch(),
        now: kumi_common::time::now_ms() as f64,
        ask: settings.model_catalog != Some(false),
        wait_ms: kumi_ai::providers::catalog::WAIT_MS,
    }));
    let kernel_factory: KernelFactory = {
        let models = models.clone();
        Rc::new(move |options| {
            let models = models.clone();
            async move {
                let checkpoint = options.checkpoint.clone();
                let result = async {
                    let binding = models.binding().await?;
                    let mut instructions = options.instructions;
                    if progress_updates {
                        instructions.push_str(
                            "\n\nFor a long task, give the producer a brief update in their language before a slow step and when \
                             you have a meaningful finding or need to change course. Say what you found or changed and what \
                             comes next, in one sentence before the tool call. Keep working in the same turn. Skip updates for \
                             quick requests, routine steps, and requests for an exact output format.",
                        );
                    }
                    let kernel = create_agent_kernel(AgentKernelOptions {
                        conversation: options.conversation,
                        instructions,
                        tools: options.tools,
                        signal: options.signal,
                        checkpoint: options.checkpoint,
                        binding,
                        max_steps: None,
                        budget: None,
                    })?;
                    // The producer's fallback carries on when their model can't; one that can't be used is said once.
                    match models.fallback_binding().await {
                        Ok(fallback) => kernel.set_fallback(fallback),
                        Err(error) => models.fallback_unusable(&error),
                    }
                    Ok::<_, RuntimeError>(Rc::new(kernel) as Rc<dyn Kernel>)
                }
                .await;
                match result {
                    Err(error) if error.kumi().is_some() => Ok(Rc::new(UnavailableKernel { error, checkpoint }) as Rc<dyn Kernel>),
                    other => other,
                }
            }
            .boxed_local()
        })
    };
    // Background workers: the conversation's model, or the one settings name for them, and a shorter answer each.
    let worker_factory: KernelFactory = {
        let models = models.clone();
        let worker_model = settings.worker_model.clone();
        Rc::new(move |options| {
            let (models, worker_model) = (models.clone(), worker_model.clone());
            async move {
                let binding = match &worker_model {
                    Some(model) => models.binding_for(model).await?,
                    None => models.binding().await?,
                };
                let kernel = create_agent_kernel(AgentKernelOptions {
                    conversation: options.conversation,
                    instructions: options.instructions,
                    tools: options.tools,
                    signal: options.signal,
                    checkpoint: options.checkpoint,
                    binding,
                    max_steps: Some(WORKER_STEPS),
                    budget: None,
                })?;
                // A worker waits out a usage limit, or carries on with the producer's fallback, as the conversation does.
                if let Ok(fallback) = models.fallback_binding().await {
                    kernel.set_fallback(fallback);
                }
                Ok(Rc::new(kernel) as Rc<dyn Kernel>)
            }
            .boxed_local()
        })
    };
    let bundled = provider.bundled_bridge_version();
    let project_store = create_project_store(&projects_dir);
    let restore_file = load_restore_file(&env)?;
    let trace = env.get("KUMI_TRACE").is_some_and(|s| s == "1");
    let absent_words: Option<Rc<str>> = absent_words.map(Rc::from);
    // Watching for Live to answer, so a chat without Live connects by itself once it does.
    let watching_live = Rc::new(Cell::new(false));
    // That watch, ended with the session: it would notice only after its look and its sleep, and on Windows a look at a
    // DAW that isn't open takes 1.5 s, past what Kumi's shutdown waits for.
    let live_watch: Rc<RefCell<Option<tokio::task::JoinHandle<()>>>> = Rc::default();
    // Whether the producer was told to restart Live (it runs another version of the bridge): said once a session.
    let restart_said = Rc::new(Cell::new(false));
    let integration_factory: IntegrationFactory = {
        let watching_live = watching_live.clone();
        let live_watch = live_watch.clone();
        let restart_said = restart_said.clone();
        let library = library.clone();
        let music = music.clone();
        let emit = emit.clone();
        let controller = controller.clone();
        let bridge = bridge.clone();
        let bundled = bundled.clone();
        let references = references.clone();
        let env = env.clone();
        Box::new(move |on_connection| {
            let Some(bridge_config) = bridge.lock().unwrap_or_else(PoisonError::into_inner).clone() else {
                return provider.without_daw(Rc::new(move |state| on_connection(state, None)));
            };
            // What the session gives any DAW's integration; the DAW's provider adds what only it has.
            let mut options = IntegrationContext::new(on_connection.clone());
            options.restore_file = Some(restore_file.clone());
            // Plain mode has no FOCUS: a polled DAW is asked about once a second, for busy and gone.
            options.focus_drawn = full_screen;
            options.on_focus = Some({
                let emit = emit.clone();
                Rc::new(move |focus| emit(SessionEvent::Focus { focus }))
            });
            options.on_pointed = Some({
                let emit = emit.clone();
                Rc::new(move |pin| emit(SessionEvent::Pointed { pin }))
            });
            options.on_transport = Some({
                let emit = emit.clone();
                let library = library.clone();
                let music = music.clone();
                Rc::new(move |transport| {
                    let playing = transport.as_ref().is_some_and(|t| t.playing);
                    if playing {
                        library.pause();
                    } else {
                        library.resume();
                    }
                    music.set_playing(playing);
                    emit(SessionEvent::Transport { transport });
                })
            });
            options.on_change = Some({
                let emit = emit.clone();
                let controller = controller.clone();
                Rc::new(move |change| {
                    let controller = controller.borrow().as_ref().and_then(Weak::upgrade);
                    if let Some(c) = controller {
                        c.watch(WatchEvent::Change(change.clone()));
                    }
                    emit(SessionEvent::Change { change });
                })
            });
            options.on_action = Some({
                let emit = emit.clone();
                let controller = controller.clone();
                Rc::new(move |action| {
                    let controller = controller.borrow().as_ref().and_then(Weak::upgrade);
                    if let Some(c) = controller {
                        c.watch(WatchEvent::Action(action.clone()));
                    }
                    emit(SessionEvent::Action(action));
                })
            });
            options.on_watch = Some({
                let emit = emit.clone();
                Rc::new(move |on| emit(SessionEvent::Watching { on }))
            });
            // A look that failed while the DAW was there (it was loading a file): the session looks again by itself.
            options.on_look_again = Some({
                let controller = controller.clone();
                Rc::new(move || {
                    if let Some(c) = controller.borrow().as_ref().and_then(Weak::upgrade) {
                        tokio::task::spawn_local(async move {
                            let _ = c.refresh().await;
                        });
                    }
                })
            });
            options.on_audition = Some({
                let emit = emit.clone();
                let controller = controller.clone();
                Rc::new(move |event| {
                    let controller = controller.borrow().as_ref().and_then(Weak::upgrade);
                    if let Some(c) = controller {
                        c.watch(WatchEvent::Audition(event.clone()));
                    }
                    emit(SessionEvent::Auditioned(event));
                })
            });
            options.on_judge = Some({
                let emit = emit.clone();
                let controller = controller.clone();
                Rc::new(move |round| {
                    let controller = controller.borrow().as_ref().and_then(Weak::upgrade);
                    if let Some(c) = controller {
                        c.watch(WatchEvent::Judged(round.clone()));
                    }
                    emit(SessionEvent::Judged(round));
                })
            });
            // What a search hears is kept, and the next search on the same device starts from what worked.
            options.search_memory = controller.borrow().as_ref().and_then(Weak::upgrade).and_then(|c| c.settings_memory());
            options.references = Some(references.clone());
            options.listener = Some({
                let store: Rc<dyn CredentialStore> = listener_store.clone();
                let env = env.clone();
                let slots = slots_file.clone();
                Rc::new(move |signal| {
                    let (store, env, slots) = (store.clone(), env.clone(), slots.clone());
                    // The listening slot's model (KUMI_LISTENER wins over it), following the slot when it's swapped.
                    async move { slots::listener(&slots, store, &env, signal).await }.boxed_local()
                })
            });
            options.on_catch_up = Some({
                let emit = emit.clone();
                Rc::new(move |catch_up| emit(SessionEvent::CatchUp { catch_up }))
            });
            if trace {
                options.on_dispatch = Some({
                    let emit = emit.clone();
                    Rc::new(move |name| emit(SessionEvent::Notice { message: format!("[MCP dispatch] {name}") }))
                });
            }
            let session = DawSession {
                env: env.clone(),
                bridge_config: bridge_config.clone(),
                project_store: project_store.clone(),
                answers: answers.clone(),
            };
            let emit = emit.clone();
            let bundled = bundled.clone();
            let controller = controller.clone();
            let watching_live = watching_live.clone();
            let live_watch = live_watch.clone();
            let restart_said = restart_said.clone();
            let env = env.clone();
            let absent_words = absent_words.clone();
            with_fallback_failure(
                provider.integration(options, &session),
                Rc::new(move || {
                    let on_connection = on_connection.clone();
                    provider.without_daw(Rc::new(move |state| on_connection(state, None)))
                }),
                Rc::new(move |failure: &KumiError| {
                    let message = failure.message.clone();
                    let installed = provider.installed_bridge_version(&bridge_config, &env);
                    let current = installed.is_some() && installed == bundled;
                    // Live still runs the bridge it loaded before an update: restarting Live is the fix whether or not
                    // the installed bridge is current (right after kumi bridge it is). Said once; the watch then
                    // connects once Live answers with the one installed.
                    let restart = failure.setup == Some(SetupFailure::RestartDaw);
                    if restart && !restart_said.replace(true) {
                        emit(SessionEvent::Notice { message: message.clone() });
                    }
                    if !current && !restart {
                        emit(SessionEvent::Notice { message });
                    } else if !watching_live.replace(true) {
                        // Said once, by the watch: its own retries fall back here too, quietly.
                        let config = bridge_config.clone();
                        let (env, answers_env, listed_env, failure_env) = (env.clone(), env.clone(), env.clone(), env.clone());
                        let absent = absent_words.clone().map(|words| Absent {
                            words,
                            opened: Rc::new(move || {
                                let listed = listed_env.clone();
                                async move {
                                    let listing = tokio::task::spawn_blocking(move || {
                                        daw_bridge::detect::list_processes(&|name| listed.get(name).cloned())
                                    })
                                    .await
                                    .unwrap_or_default();
                                    provider.running_now(&listing)
                                }
                                .boxed_local()
                            }),
                        });
                        *live_watch.borrow_mut() = Some(tokio::task::spawn_local(connect_when_daw_answers(
                            move || provider.bridge_answers(&config, &answers_env),
                            move || provider.app_open(&env),
                            move || provider.start_failure(&failure_env),
                            provider.watch_words(),
                            absent,
                            controller.clone(),
                            emit.clone(),
                            watching_live.clone(),
                            restart,
                            PACE,
                        )));
                    }
                }),
            )
        })
    };
    let mut options = SessionOptions::new(kernel_factory, integration_factory, emit.clone());
    options.device = device;
    options.audio = Some(crate::login::audio_service(&inference.auth_file, &settings_file, &env));
    // The session speaks the words of the DAW it works with (Live's for Live).
    options.profile = *provider.profile();
    // A DAW Kumi only reads: the session builds nothing, and offers and says nothing that changes it.
    options.reads_only = provider.reads_only();
    options.conversations = conversations.map(|store| store as Rc<dyn ConversationStore>);
    options.log = log;
    options.resume = taken_up;
    // Kumi's database keeps notes, techniques, lessons and gaps, with what earlier Kumis kept in files
    // read in. When it can't open, they stay in their files this time, as before, and Kumi says so once.
    let files = json_files(&env)?;
    let database = StoreClient::open(load_db_file(&env)?.into(), files.clone(), kumi_common::time::now_ms()).await;
    let database_notice = match &database {
        Ok((_, Ok(imported))) => Some(imported.sentences().join(" ")).filter(|said| !said.is_empty()),
        Ok((_, Err(why))) => {
            Some(format!("Kumi couldn't read in the notes and techniques kept in files this time ({why}); it tries again next start."))
        }
        Err(why) => Some(format!("Your notes, techniques and lessons stay in their files this time: {why}.")),
    };
    // Files the start named as not whole aren't named again a turn later.
    let named = match &database {
        Ok((_, Ok(imported))) => imported.not_whole.clone(),
        _ => vec![],
    };
    let database = database.ok().map(|(client, _)| client);
    options.memory = Some(match &database {
        Some(client) => Rc::new(SqliteMemoryStore::with_places(client.clone(), crate::daw::registry::places())) as Rc<dyn MemoryStore>,
        None => kumi_agent::core::memory::create_memory_store_in(
            MemoryStoreOptions { projects_dir: projects_dir.clone().into(), producer_file: load_memory_file(&env)?.into() },
            crate::daw::registry::places(),
        ),
    });
    options.studies =
        Some(kumi_agent::core::study::Studies::new(projects_dir.into(), crate::daw::registry::places(), log_redactor(secrets)));
    options.listen = true;
    options.recipes = Some(create_recipe_store(load_recipes_dir(&env)?));
    options.techniques = Some(match &database {
        Some(client) => Rc::new(SqliteTechniqueStore::new(client.clone())) as Rc<dyn TechniqueStore>,
        None => create_technique_store(load_techniques_file(&env)?),
    });
    options.playbook = Some(match &database {
        Some(client) => Rc::new(SqlitePlaybookStore::new(client.clone())) as Rc<dyn PlaybookStore>,
        None => create_playbook_store(load_playbook_file(&env)?),
    });
    // An older Kumi open beside this one writes the files: what it changes comes in a turn later.
    options.files = database.as_ref().map(|client| FileSync::new(client.clone(), files, &named));
    options.store = database;
    let goals = load_goals_dir(&env)?;
    options.objectives = Some(create_objective_store(goals.clone()));
    options.references = Some(references);
    options.goals = Some(create_goal_store(goals));
    options.gaps = Some(load_gaps_file(&env)?);
    options.timings = Some(load_timings_file(&env)?);
    options.watch = Some(VideoDirectories { videos_dir: load_videos_dir(&env)?, tools_dir: tools_dir.clone() });
    options.web = true;
    options.library = Some(library.clone());
    options.preset_dir = Some(std::path::Path::new(&crate::config::kumi_dir(&env)).join("presets"));
    options.design_dir = Some(std::path::Path::new(&crate::config::kumi_dir(&env)).join("audio").join("design"));
    options.music = Some(music.clone());
    // /model, /effort, /fast, /login and /logout ask the session, which has the models (the kernel's come from them too).
    options.models = Some(models.clone() as Rc<dyn crate::models::ModelController>);
    // /slots and /map, which the session answers: which model does each listening job, and the library's sounds and
    // the songs on their maps, read each time /map opens.
    options.slots = Some(slots_context);
    options.map = Some(crate::map::loader(library.clone(), load_library_dir(&env)?.into(), music.clone()));
    options.map_key = Some(crate::map::keyer(library.clone(), load_library_dir(&env)?.into(), music.clone()));
    options.map_near = Some(crate::map::nearer(library.clone()));
    options.jobs = Some(JobsOptions {
        worker_factory,
        max: settings.max_jobs.map(|n| n as usize).unwrap_or(DEFAULT_MAX_JOBS),
        // Beside the goals: a Set's interrupted jobs and unheard reports, for the next time Kumi runs.
        store: Some(create_job_store(load_goals_dir(&env)?)),
    });
    let session = Rc::new(create_session(options)?);
    *controller.borrow_mut() = Some(Rc::downgrade(&session));
    let (fetch_tx, mut fetch_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    configure_programs(ProgramDefaults {
        tools_dir: Some(tools_dir.clone()),
        on_fetch: Some(Arc::new(move |message| {
            let _ = fetch_tx.send(message.to_string());
        })),
    });
    let fetch_notices = {
        let emit = emit.clone();
        tokio::task::spawn_local(async move {
            while let Some(message) = fetch_rx.recv().await {
                emit(SessionEvent::Notice { message })
            }
        })
    };
    // Learning the producer's sounds and music goes on in the background of a session that stays; a request with -p
    // only reads what's learned.
    if learn {
        library.start();
        music.start();
    }
    // What the session does as it ends, once its front end has let go.
    let ending = async move {
        catalog.abort();
        models.close();
        fetch_notices.abort();
        configure_programs(ProgramDefaults::default());
        if let Some(task) = live_watch.borrow_mut().take() {
            task.abort();
        }
        controller.borrow_mut().take();
        // Each learner stops its own worker and releases its own lock. Give both their grace
        // concurrently, so one slow worker cannot eat the other one's shutdown budget.
        tokio::join!(library.close(), music.close());
    }
    .boxed_local();
    Ok((Built { session: InProcess::new(session), ending: Some(ending) }, database_notice))
}
