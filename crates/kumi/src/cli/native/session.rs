//! Terminal session startup, UI and DAW switching.
use super::*;
#[cfg(test)]
use crate::session::{connect_when_daw_answers, Absent, Pace, Reconnect};
use crate::{
    history::open_input_history,
    session::{add_credentials, build_session, Recipe},
    terminal::{create_terminal, Terminal, TerminalOptions},
    tui::app::{create_tui, AwaySettings, ConnectDaw, ContextMeter, MapHover, MapMoves, PanelTab, TuiOptions},
    voice::{create_voice_control, VoiceControlOptions},
};
use async_trait::async_trait;
use kumi_agent::core::{
    contracts::*,
    protocol::{op, SessionHandle},
    threaded::{Build, Built, Starting, Threaded},
};
use kumi_agent::gone_words;
#[cfg(test)]
use kumi_daw::provider::WatchWords;
use kumi_daw::setup::SetupSession;
use std::{
    cell::Cell,
    rc::Weak,
    sync::{Arc, Mutex, PoisonError},
};
/// How often Kumi looks for a DAW the producer opened while its session isn't connected.
const FOLLOW_MS: u64 = 2_000;
/// How long the session's own DAW stays gone before Kumi follows the producer to a DAW that was open beside it: a restart
/// of it (Live after a plug-in's install, say) isn't a move to another DAW. A DAW opened since is followed at once.
const GONE_MS: u64 = 20_000;
/// While the session is connected, every how many looks Kumi notes which DAWs are open beside its own.
const CONNECTED_LOOKS: u32 = 5;

/// What a look for a DAW the producer opened found: the DAWs open, and the DAW to follow to.
struct Looked {
    open: Vec<kumi_types::daw::DawId>,
    follow: Option<kumi_types::daw::DawId>,
}

/// Following the producer to the DAW they open: while the session isn't connected, each look (`look`) says which DAW is
/// open instead of the session's own, `current` ([`crate::daw::to_follow`]), and the screen is handed it: it closes Kumi,
/// to open again with that DAW, once nothing would be lost, and until then the next look hands it again. A DAW that was
/// open beside the session's own (`open_at_start`, then what the looks see) is handed only once the session's own has
/// been gone `gone_ms`. Ends once handed over, or when the session or the screen has gone. The session is read through
/// its handle, as the screen reads it.
async fn follow_the_daw<L, F>(
    current: kumi_types::daw::DawId,
    open_at_start: Vec<kumi_types::daw::DawId>,
    look: L,
    session: Weak<dyn SessionHandle>,
    terminal: Rc<RefCell<Option<Weak<dyn Terminal>>>>,
    look_ms: u64,
    gone_ms: u64,
) where
    L: Fn() -> F,
    F: std::future::Future<Output = Looked>,
{
    // The DAWs open beside the session's own when it was last seen open (None: not this run), and since when it's gone.
    let mut beside = open_at_start.contains(&current).then_some(open_at_start);
    let mut gone: Option<std::time::Instant> = None;
    let mut looks: u32 = 0;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(look_ms)).await;
        let Some(session) = session.upgrade() else { break };
        let connected = session.status().connection == ConnectionState::Connected;
        drop(session);
        looks = looks.wrapping_add(1);
        if connected {
            gone = None;
            if looks % CONNECTED_LOOKS != 0 {
                continue;
            }
        }
        let Looked { open, follow } = look().await;
        if connected || open.contains(&current) {
            (beside, gone) = (Some(open), None);
        } else if beside.is_some() {
            gone.get_or_insert_with(std::time::Instant::now);
        }
        let Some(daw) = follow.filter(|_| !connected) else { continue };
        let restarting = beside.as_ref().is_some_and(|beside| beside.contains(&daw))
            && gone.is_some_and(|since| since.elapsed() < std::time::Duration::from_millis(gone_ms));
        if restarting {
            continue;
        }
        let Some(ui) = terminal.borrow().as_ref().and_then(Weak::upgrade) else { break };
        if ui.follow_daw(daw) {
            break;
        }
    }
}

/// Live's watch, as its unit tests drive it: Live's words.
#[cfg(test)]
async fn connect_when_live_answers<F, A, O, B, S>(
    answers: F,
    live_open: O,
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
    S: Reconnect + ?Sized,
{
    let words = live_words();
    connect_when_daw_answers(answers, live_open, || async { None }, words, None, controller, emit, watching, told, pace).await
}
/// Live's words for its watch, as the DAW table has them.
#[cfg(test)]
fn live_words() -> WatchWords {
    crate::daw::provider(kumi_types::daw::DawId::Ableton).expect("Live is registered").watch_words()
}
/// The session as the DAW's first-run setup reaches it, on this thread (the session may be on one of its own): setup puts
/// the bridge it found where the session's integration starts from, and reconnects the session; and it asks what's open.
struct SessionForSetup {
    session: Weak<dyn SessionHandle>,
    /// Where setup puts the bridge it found ...
    bridge: Rc<RefCell<Option<String>>>,
    /// ... and where the session's integration reads it, from either thread.
    shared: Arc<Mutex<Option<String>>>,
}

#[async_trait(?Send)]
impl SetupSession for SessionForSetup {
    async fn reconnect(&self) -> Result<(), RuntimeError> {
        // The bridge setup found goes where the session's integration starts from, before it reconnects.
        *self.shared.lock().unwrap_or_else(PoisonError::into_inner) = self.bridge.borrow().clone();
        let session = self.session.upgrade().ok_or_else(|| RuntimeError::plain("Kumi's session has ended"))?;
        session.op(op::Reconnect {}).await
    }
    fn open_set(&self) -> Option<String> {
        self.session.upgrade()?.open_set()
    }
}

/// Where the session is being built: on a thread of its own, started already (with what its database said as it opened,
/// to come), or here, from its recipe, once this thread gets to it (a test's stand-ins).
enum Building {
    Thread(Starting, tokio::sync::oneshot::Receiver<Option<String>>),
    Here(Recipe),
}

/// The session as the front end holds it: its handle, its thread (when it has one of its own), what it does as it ends
/// (when built on this thread), and what its database said as it opened.
type Started = (Rc<dyn SessionHandle>, Option<Rc<Threaded>>, Option<LocalBoxFuture<'static, ()>>, Option<String>);

pub(super) async fn run_session(io: CliIo, config: AppConfig, secrets: &mut Vec<String>, answers: Answers) -> Result<i32, RuntimeError> {
    let (inference, bridge_config, bridge_missing, resume, daw, print) = match config {
        AppConfig::InferenceOnly { inference, bridge_missing, resume, daw, print } => {
            (inference, None, bridge_missing.unwrap_or(false), resume, daw, print)
        }
        AppConfig::Live { inference, bridge_config, resume, daw, print } => (inference, Some(bridge_config), false, resume, daw, print),
        _ => unreachable!(),
    };
    // The DAW this session works with: the one chosen (config), else Live.
    let provider = crate::daw::provider(daw.unwrap_or(kumi_types::daw::DawId::Ableton)).expect("a chosen DAW is registered");
    crate::daw::work_with(provider.id());
    // The DAW used last decides only among several bridges Kumi picks between by itself.
    if bridge_config.is_some() {
        crate::daw::remember_started(provider, &io.env);
    }
    let mode = if bridge_config.is_some() { "live" } else { "inference-only" };
    add_credentials(&inference, secrets).await;
    let settings_file = load_settings_file(&io.env)?;
    let settings = read_settings(&settings_file);
    let away = AwaySettings {
        notifications: settings.notifications.as_deref() != Some("off"),
        live_status_bar: settings.live_status_bar != Some(false),
        answer_after: settings.answer_after.unwrap_or(AwaySettings::default().answer_after),
    };
    let terminal: Rc<RefCell<Option<Weak<dyn Terminal>>>> = Rc::new(RefCell::new(None));
    // Where what a session in this thread says goes: the front end. One on a thread of its own says it through its handle.
    let to_screen: Rc<dyn Fn(SessionEvent)> = {
        let terminal = terminal.clone();
        Rc::new(move |event| {
            let terminal = terminal.borrow().as_ref().and_then(Weak::upgrade);
            if let Some(terminal) = terminal {
                terminal.handle_event(event)
            }
        })
    };
    // What's new since this home's Kumi last started. A home an earlier Kumi used (an update kept the app
    // before it, or Kumi's database is there) is updated, not new, the first time it has no version noted.
    let used_before = {
        let home = std::path::Path::new(&settings_file).parent().unwrap_or(std::path::Path::new("."));
        home.join("app.previous").exists() || home.join("kumi.db").exists()
    };
    let whats_new_on = settings.whats_new != Some(false);
    let instant = settings.instant_phrases != Some(false);
    let copy_on_select = settings.copy_on_select != Some(false);
    let (mouse, transcript_on_quit) = (settings.mouse.as_deref() != Some("off"), settings.transcript_on_quit != Some(false));
    let full_repaint = settings.full_repaint;
    let context_meter = match settings.context_meter.as_deref() {
        Some("always") => ContextMeter::Always,
        Some("off") => ContextMeter::Off,
        _ => ContextMeter::Auto,
    };
    // ("system", or none set: the terminal's)
    let theme = match settings.theme.as_deref() {
        Some("dark") => Some(&crate::tui::style::DARK),
        Some("light") => Some(&crate::tui::style::LIGHT),
        Some("colorblind") => Some(&crate::tui::style::COLOR_BLIND),
        _ => None,
    };
    let projects_dir = load_projects_dir(&io.env)?;
    // Each Set's kept conversations, while Live may come in this session, or when the producer asked for one: the
    // session keeps them; here they're only looked in, for the one asked for.
    let keep_days = settings.conversations.as_ref().and_then(|c| c.keep_days);
    let keeps = bridge_config.is_some() || bridge_missing || resume.is_some();
    let conversations = keeps
        .then(|| kumi_agent::core::conversations::create_conversation_store_in(&projects_dir, keep_days, crate::daw::registry::places()));
    // The conversation asked for is found before anything shows: a word that names none says so, and Kumi stops there.
    // Only this DAW's conversations (and imported ones) go on here: another DAW's goes on in that DAW (review L4).
    let ours = |place: &str| kumi_types::place::kept_for(place, provider.id());
    let (taken_up, choose, resume_notice) = match (&resume, &conversations) {
        (Some(Resume::Named(word)), Some(store)) => match store.find(word).await? {
            ConversationMatch::One(row) if !ours(&row.place) => {
                io.err.write(&format!("{}\n", elsewhere_words(&row, io.command())));
                return Ok(1);
            }
            ConversationMatch::One(row) => (Some((row.place, row.id)), None, None),
            ConversationMatch::Several(_) => (None, Some(word.clone()), None),
            ConversationMatch::Gone => {
                io.err.write(&format!("{}\n", gone_words(store.days_kept().await)));
                return Ok(1);
            }
            ConversationMatch::None => {
                let word: String = word.chars().filter(|c| !c.is_control()).collect();
                io.err.write(&format!("No conversation {}. {} -r lists them.\n", string::head(&word, 60), io.command()));
                return Ok(1);
            }
        },
        (Some(Resume::Last), Some(store)) => match store.all().await?.into_iter().find(|row| ours(&row.place)) {
            Some(row) => (Some((row.place, row.id)), None, None),
            None => (None, None, Some("No conversation is kept yet, so this one starts afresh.".to_string())),
        },
        (Some(Resume::Pick), _) => (None, Some(String::new()), None),
        _ => (None, None, None),
    };
    let tools_dir = load_tools_dir(&io.env)?;
    let bundled = provider.bundled_bridge_version();
    // A DAW asked for (--daw, KUMI_DAW, a bridge configuration given) is the one Kumi works with. Otherwise Kumi follows
    // the producer to the DAW they open, and while none is open it says to open one of theirs, not how to make this one
    // answer, when they work in several.
    let asked = crate::config::take_daw(&io.args, &io.env).ok().and_then(|(_, asked)| asked);
    let given = io.args.first().is_some_and(|arg| arg == "--bridge-config");
    // (one request with -p is answered with what's open now, and ends)
    let follows = asked.is_none() && !given && print.is_none() && (bridge_config.is_some() || bridge_missing);
    let absent_words = follows.then(|| crate::daw::open_one_words(&io.env)).flatten();
    // A test's answer for which DAWs run at each look for one the producer opened.
    let running_stand_in = answers.get::<crate::daw::RunningDaws>().cloned();
    // Where the session finds Live: first-run setup sets it once the bridge is in place, and the session reads it from
    // where its thread reaches it as it reconnects (`SessionForSetup`).
    let live_config = Rc::new(RefCell::new(bridge_config.clone()));
    let session_bridge = Arc::new(Mutex::new(bridge_config.clone()));
    let full_screen = io.input.is_tty() && io.out.is_tty() && io.env.get("KUMI_UI").map(String::as_str) != Some("plain");
    // Live may come later in this session, once first-run setup has put the bridge in place.
    let live_possible = bridge_config.is_some() || bridge_missing;
    // The session: on a thread of its own, so no front end waits on what it does (the full screen, plain mode and -p
    // alike). A test's stand-ins can't cross to another thread, so a session given them is built in this one.
    let recipe = Recipe {
        daw: provider.id(),
        env: io.env.clone(),
        inference: inference.clone(),
        settings_file: settings_file.clone(),
        settings: settings.clone(),
        keeps,
        taken_up,
        secrets: secrets.clone(),
        learn: print.is_none(),
        full_screen,
        progress_updates: full_screen && print.is_none(),
        absent_words,
        bridge: session_bridge.clone(),
    };
    let building = if io.threaded && answers.is_empty() {
        let (said, heard) = tokio::sync::oneshot::channel();
        let build: Build = Box::new(move |emit| {
            async move {
                let (built, notice) = build_session(recipe, Answers::default(), emit).await?;
                let _ = said.send(notice);
                Ok(built)
            }
            .boxed_local()
        });
        Building::Thread(Threaded::start(build)?, heard)
    } else {
        Building::Here(recipe)
    };
    // While the session's thread builds it, this one does what needs no session. It asks the terminal what it is (a
    // terminal its environment keeps quiet, the Linux console or a dumb one, isn't asked, nor one whose producer said not
    // to, `KUMI_PROBE=off`): the answer crosses the terminal meanwhile. It's given back once its last answer (DA1) is in,
    // so ctrl+c still stops a slow start; one that hasn't answered within the wait stays raw, read by the probe, until
    // the screen takes it, so answers that come late are read rather than echoed. And it reads the input history,
    // each line redacted again with the keys known now. A session that can't start ends the wait for the terminal, and is
    // said first, as before.
    let platform = kumi_types::system::platform();
    let profile = (print.is_none() && full_screen && io.probe).then(|| crate::tui::alerts::detect_terminal_profile(&io.env, platform));
    let probes = profile.as_ref().is_some_and(|profile| profile.status) && io.env.get("KUMI_PROBE").map(String::as_str) != Some("off");
    // (Unix: a ctrl+c the held terminal keeps from the producer is raised as its signal. Windows' console has no such
    // way back, so there the terminal is asked once the session is built, just before the screen, as before.)
    let asking = if probes && cfg!(unix) { crate::tui::probe::ask(&io.input, &io.out) } else { None };
    let failed = Signal::new();
    // (`biased`: the questions are out already; the history is read while they're answered and the session builds)
    let (_, history, built) = tokio::join!(
        biased;
        async {
            if let Some(asking) = &asking {
                asking.answered(crate::tui::probe::BUDGET, &failed).await;
            }
        },
        async {
            load_input_history_file(&io.env)
                .map(|file| Rc::new(RefCell::new(open_input_history(Some(file.into()), secrets.clone()))))
        },
        async {
            let built: Result<Started, RuntimeError> =
                match building {
                    Building::Thread(starting, heard) => match starting.ready().await {
                        Ok(threaded) => Ok((threaded.clone(), Some(threaded), None, heard.await.ok().flatten())),
                        Err(error) => Err(error),
                    },
                    Building::Here(recipe) => build_session(recipe, answers.clone(), to_screen)
                        .await
                        .map(|(Built { session, ending }, notice)| (session, None, ending, notice)),
                };
            if built.is_err() {
                failed.cancel();
            }
            built
        },
    );
    let (session, threaded, mut ending, database_notice) = built?;
    let history = history?;
    // The DAW's first-run setup reaches the session as one of its own, on this thread.
    let setup_session: Rc<dyn SetupSession> =
        Rc::new(SessionForSetup { session: Rc::downgrade(&session), bridge: live_config.clone(), shared: session_bridge });
    let setup_reaches = Rc::new(RefCell::new(Some(Rc::downgrade(&setup_session))));
    // What the session says of the DAW's bridge: missing, or older than this Kumi's.
    let bridge = provider.bridge_state(&io.env, bridge_config.is_some(), bridge_missing, bundled.as_deref(), io.command());
    let bridge_notice = bridge.notice;
    let notice = match (bridge_notice, database_notice) {
        (Some(bridge), Some(database)) => Some(format!("{bridge} {database}")),
        (bridge, database) => bridge.or(database),
    };
    // An older credential file that couldn't be made readable only by the producer (Windows), said once.
    let notice = match (notice, kumi_ai::auth::store::unprotected_notice()) {
        (Some(notice), Some(credentials)) => Some(format!("{notice} {credentials}")),
        (notice, credentials) => notice.or(credentials),
    };
    let notice = match (notice, resume_notice) {
        (Some(notice), Some(resume)) => Some(format!("{notice} {resume}")),
        (notice, resume) => notice.or(resume),
    };
    // Several DAWs open and none asked for: which one Kumi works with, and how to switch.
    let also = if asked.is_none() {
        let others = crate::daw::also_running(provider.id(), &|other| other.running_now(&crate::daw::processes_in(&io.env)));
        crate::daw::also_running_words(provider.id(), &others, &io.env)
    } else {
        None
    };
    let notice = match (notice, also) {
        (Some(notice), Some(also)) => Some(format!("{notice} {also}")),
        (notice, also) => notice.or(also),
    };
    // In the app, first-run setup puts the bridge in place instead, with the DAW restarting around it (where it runs).
    let connect_why = bridge.why;
    let update_after = Rc::new(Cell::new(false));
    // The DAW Kumi opens again with once this run closes, and whether it was asked for (/daw, setup's question) or
    // followed to (the producer opened it).
    let daw_after: Rc<Cell<Option<(kumi_types::daw::DawId, bool)>>> = Rc::default();
    // What /daw offers: the DAWs on this computer (or with a bridge in), by this session's environment.
    let here: crate::daw::Here = io.daws_here.clone().unwrap_or_else(|| {
        let env = io.env.clone();
        Rc::new(move |id| crate::daw::provider(id).is_some_and(|other| other.here(&env) || other.bridge_installed(&env)))
    });
    crate::daw::offer_here(here.clone());
    // /daw <name>: Kumi closes and opens again with that DAW. Offered once the producer works with more than Live, or has
    // another DAW here.
    let offers_daw = provider.id() != kumi_types::daw::DawId::Ableton
        || crate::daw::providers().into_iter().any(|other| other.id() != kumi_types::daw::DawId::Ableton && here(other.id()));
    let switch_daw = offers_daw.then(|| {
        let daw_after = daw_after.clone();
        Rc::new(move |daw| daw_after.set(Some((daw, true)))) as Rc<dyn Fn(kumi_types::daw::DawId)>
    });
    // Kumi follows the producer to the DAW they open (`follow_the_daw`): it closes, and opens again with that one.
    let follow_daw = follows.then(|| {
        let daw_after = daw_after.clone();
        Rc::new(move |daw| daw_after.set(Some((daw, false)))) as Rc<dyn Fn(kumi_types::daw::DawId)>
    });
    // A first run with several DAWs here, no bridge yet and none open: setup asks which, remembers it, and opens Kumi
    // again with it when it isn't this run's (review L2).
    let ask_daw = if asked.is_none() && bridge_missing {
        crate::daw::to_ask(&io.env, &|other| other.here(&io.env), &|other| other.running_now(&crate::daw::processes_in(&io.env)))
    } else {
        vec![]
    };
    let pick_daw = (!ask_daw.is_empty()).then(|| {
        let (daw_after, env, current) = (daw_after.clone(), io.env.clone(), provider.id());
        Rc::new(move |daw| {
            crate::daw::remember_used(daw, &env);
            if daw != current {
                daw_after.set(Some((daw, true)));
            }
        }) as Rc<dyn Fn(kumi_types::daw::DawId)>
    });
    let updates = update::UpdateControl {
        current: KUMI_VERSION.into(),
        check: {
            let env = io.env.clone();
            let installed = io.installed();
            Rc::new(move || {
                let env = env.clone();
                async move {
                    if installed {
                        install::check_release(&env, None).await
                    } else {
                        update::check_checkout(CheckIo::default()).await
                    }
                }
                .boxed_local()
            })
        },
        request: {
            let update_after = update_after.clone();
            Rc::new(move || update_after.set(true))
        },
    };
    // What's new is for someone reading it: the full screen, or plain lines at a terminal (a screen reader).
    // A script piping Kumi neither sees it nor uses it up.
    let whats_new = if full_screen || io.input.is_tty() {
        crate::whats_new::at_start(&settings_file, KUMI_VERSION, used_before, whats_new_on)
    } else {
        None
    };
    // What /export and /share take out: what `kumi report` takes out, as this computer knows it at each export.
    let redact = crate::export::redactor_maker(&io.env);
    // -p's front end, for what it said as its request ended.
    let mut printing: Option<crate::print::Print> = None;
    let ui: Rc<dyn Terminal> = if let Some(print) = print.clone() {
        let front = crate::print::Print::new(crate::print::PrintOptions {
            session: session.clone(),
            request: print.request,
            json: print.json,
            out: io.out.clone(),
            err: io.err.clone(),
            secrets: secrets.clone(),
            instant,
            startup_notice: notice,
        });
        printing = Some(front.clone());
        Rc::new(front)
    } else if full_screen {
        let mut options = TuiOptions::new(session.clone(), io.input.clone(), io.out.clone(), mode);
        // What the terminal said of itself, asked once as the screen starts: its answers come before what its environment
        // says of it, which stays the fallback. It's given back as it was now, before the screen takes it (and notes how
        // to leave it).
        let asking = match asking {
            None if probes => {
                let asking = crate::tui::probe::ask(&io.input, &io.out);
                if let Some(asking) = &asking {
                    asking.answered(crate::tui::probe::BUDGET, &Signal::new()).await;
                }
                asking
            }
            asking => asking,
        };
        if let (Some(probed), Some(profile)) = (asking.map(crate::tui::probe::Asking::end), profile) {
            let version = probed.answers.version.clone();
            options.terminal = Some(profile.answered(&probed.answers, &io.env, platform));
            let depth = crate::tui::style::detect_color_depth_here();
            options.color_depth = Some(crate::tui::style::answered_color_depth(depth, version.as_deref(), &io.env));
            options.typeahead = probed.read;
        }
        options.redact = Some(redact);
        options.command = io.command().to_string();
        options.reveal = Some(Rc::new(crate::export::reveal));
        options.startup_notice = if connect_why.is_some() { None } else { notice };
        options.choose_conversation = choose.clone();
        options.whats_new = whats_new;
        options.away = away;
        options.instant = instant;
        options.copy_on_select = copy_on_select;
        options.mouse = mouse;
        options.transcript_on_quit = transcript_on_quit;
        options.full_repaint = full_repaint;
        options.context_meter = context_meter;
        options.keys = read_keys(&load_keys_file(&io.env)?);
        options.theme = theme;
        options.next_time = install::next_time(&io.env);
        options.connect_live = live_possible.then(|| ConnectDaw {
            why: connect_why,
            bridge: bundled.clone().unwrap_or_default(),
            live: provider.setup(&io.env, live_config.clone(), given, setup_reaches.clone()),
            asked: asked.is_some(),
        });
        options.secrets = secrets.clone();
        options.history = Some(history);
        options.open_browser = Some(Rc::new(login::open_browser));
        // Over SSH, the producer's browser and clipboard are on another computer: ChatGPT signs in with a code, and
        // copying goes through the terminal alone.
        options.remote = io.env.get("SSH_CONNECTION").is_some_and(|value| !value.is_empty());
        if !options.remote {
            options.copy = Some(Rc::new(login::copy_to_clipboard));
        }
        options.editor = crate::tui::external_editor::editor_command(|name| io.env.get(name).cloned());
        options.reach = Some({
            let env = io.env.clone();
            Rc::new(move || {
                let env = env.clone();
                async move { login::reach_sign_in(&env, None).await }.boxed_local()
            })
        });
        options.updates = Some(updates);
        options.switch_daw = switch_daw;
        options.follow_daw = follow_daw;
        options.ask_daw = ask_daw;
        options.pick_daw = pick_daw;
        options.willington = provider.toggle(&io.env);
        // /map's points play through Kumi's player (Space).
        options.player = Some(Rc::new(kumi_media::audio::player::Player::new()));
        // PALETTE's MAKE rows and d on the map keep the sounds they make here.
        options.design_dir = Some(std::path::Path::new(&crate::config::kumi_dir(&io.env)).join("audio").join("design"));
        options.voice = Some(Rc::new(create_voice_control(VoiceControlOptions {
            env: Some(io.env.clone()),
            tools_dir,
            settings_file: settings_file.clone(),
            open: Some(Rc::new(login::open_browser)),
            platform: None,
        })));
        options.panel_tab = Some(PanelTab {
            load: {
                let settings_file = settings_file.clone();
                Rc::new(move || read_settings(&settings_file).panel_tab)
            },
            save: {
                let settings_file = settings_file.clone();
                Rc::new(move |id| {
                    let mut settings = read_settings(&settings_file);
                    settings.panel_tab = Some(id.into());
                    let _ = write_settings(&settings_file, &serde_json::to_value(&settings).unwrap());
                })
            },
        });
        // h on the map: whether its points play as the mouse comes to them, kept in settings.json (only when they don't).
        options.map_hover = Some(MapHover {
            load: {
                let settings_file = settings_file.clone();
                Rc::new(move || read_settings(&settings_file).map_hover != Some(false))
            },
            save: {
                let settings_file = settings_file.clone();
                Rc::new(move |on| {
                    let mut settings = read_settings(&settings_file);
                    settings.map_hover = Some(on);
                    let _ = write_settings(&settings_file, &serde_json::to_value(&settings).unwrap());
                })
            },
        });
        // The sounds dragged on the map: their places, by their files, in map-moves.json.
        if let Ok(moves_file) = crate::config::load_map_moves_file(&io.env) {
            let moves_file = std::path::PathBuf::from(moves_file);
            options.map_moves = Some(MapMoves {
                load: {
                    let moves_file = moves_file.clone();
                    Rc::new(move || {
                        std::fs::read(&moves_file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
                    })
                },
                save: Rc::new(move |moves| {
                    let partial = moves_file.with_extension("json.part");
                    let written =
                        serde_json::to_vec(moves).map_err(std::io::Error::other).and_then(|bytes| std::fs::write(&partial, bytes));
                    let _ = written.and_then(|()| std::fs::rename(&partial, &moves_file));
                }),
            });
        }
        Rc::new(create_tui(options))
    } else {
        // Plain mode reaches the session through its protocol, its models with it, as the screen does.
        let mut options = TerminalOptions::new(session.clone(), io.input.clone(), io.out.clone(), mode);
        options.startup_notice = notice;
        options.redact = Some(redact);
        options.command = io.command().to_string();
        options.choose_conversation = choose.clone();
        options.whats_new = whats_new;
        options.instant = instant;
        options.next_time = install::next_time(&io.env);
        options.secrets = secrets.clone();
        options.history = Some(history);
        options.updates = Some(updates);
        options.switch_daw = switch_daw;
        options.follow_daw = follow_daw;
        options.willington = provider.toggle(&io.env);
        Rc::new(create_terminal(options))
    };
    *terminal.borrow_mut() = Some(Rc::downgrade(&ui));
    let interrupt = SignalTask(io.signals.then(|| {
        let ui = ui.clone();
        tokio::task::spawn_local(async move {
            loop {
                if tokio::signal::ctrl_c().await.is_err() {
                    break;
                }
                ui.interrupt();
            }
        })
    }));
    #[cfg(unix)]
    let terminate = SignalTask(if io.signals {
        let ui = ui.clone();
        let mut signal =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|e| RuntimeError::plain(e.to_string()))?;
        Some(tokio::task::spawn_local(async move {
            if signal.recv().await.is_some() {
                ui.close().await;
            }
        }))
    } else {
        None
    });
    // SIGQUIT (ctrl+\ where the terminal isn't raw): Kumi closes as for SIGTERM, but not while the terminal is lent to
    // the producer's editor, whose key it was.
    #[cfg(unix)]
    let quit = SignalTask(if io.signals {
        let ui = ui.clone();
        let mut signal =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::quit()).map_err(|e| RuntimeError::plain(e.to_string()))?;
        Some(tokio::task::spawn_local(async move {
            while signal.recv().await.is_some() {
                if !ui.lent() {
                    ui.close().await;
                    break;
                }
            }
        }))
    } else {
        None
    });
    // The session's thread ending on its own (a panic there) ends the screen in order: the terminal given back, then what
    // it said, and Kumi ends with 1. `-p` hears it as its request's error.
    let fatal: Rc<RefCell<Option<String>>> = Rc::default();
    if let Some(threaded) = &threaded {
        let (fatal, ui, closes) = (fatal.clone(), Rc::downgrade(&ui), print.is_none());
        threaded.on_fatal(Rc::new(move |why| {
            *fatal.borrow_mut() = Some(why);
            if let Some(ui) = ui.upgrade().filter(|_| closes) {
                tokio::task::spawn_local(ui.close());
            }
        }));
    }
    let running = ui.run();
    // Following the producer to the DAW they open: one listing a look, made off the screen's thread, or a test's answer.
    let following = follows.then(|| {
        let (env, current) = (io.env.clone(), provider.id());
        let stand_in = running_stand_in.clone();
        let open_at_start: Vec<kumi_types::daw::DawId> = match &stand_in {
            Some(running) => (running.0)(),
            None => crate::daw::providers()
                .filter(|other| other.running_now(&crate::daw::processes_in(&io.env)))
                .map(|other| other.id())
                .collect(),
        };
        tokio::task::spawn_local(follow_the_daw(
            current,
            open_at_start,
            move || {
                let (env, stand_in) = (env.clone(), stand_in.clone());
                async move {
                    let open: Vec<kumi_types::daw::DawId> = match stand_in {
                        Some(running) => (running.0)(),
                        None => {
                            let listed = env.clone();
                            let listing =
                                tokio::task::spawn_blocking(move || daw_bridge::detect::list_processes(&|name| listed.get(name).cloned()))
                                    .await
                                    .unwrap_or_default();
                            crate::daw::providers().filter(|other| other.running_now(&listing)).map(|other| other.id()).collect()
                        }
                    };
                    let follow = crate::daw::to_follow(current, &env, &|other| open.contains(&other.id())).map(|other| other.id());
                    Looked { open, follow }
                }
            },
            Rc::downgrade(&session),
            terminal.clone(),
            FOLLOW_MS,
            GONE_MS,
        ))
    });
    let settings = read_settings(&settings_file);
    let update_check =
        if print.is_none() && settings.update_check != Some(false) && !io.env.get("KUMI_NO_UPDATE_CHECK").is_some_and(|s| !s.is_empty()) {
            let cache = std::path::Path::new(&settings_file)
                .parent()
                .unwrap_or(std::path::Path::new("."))
                .join("update-check.json")
                .to_string_lossy()
                .into_owned();
            let env = io.env.clone();
            let installed = io.installed();
            let ui = ui.clone();
            Some(tokio::task::spawn_local(async move {
                let latest = if installed {
                    install::newer_release(&cache, &env, None, None).await
                } else {
                    update::newer_kumi(CheckIo { cache_file: cache, ..Default::default() }).await
                };
                if let Some(latest) = latest {
                    ui.offer_update(&latest);
                }
            }))
        } else {
            None
        };
    let code = running.await;
    // The conversation asked for as Kumi started may not be the one going on now: opened again after an update, Kumi
    // carries on with this one.
    let going = if update_after.get() {
        session.op(op::ConversationNow {}).await.ok().flatten().filter(|now| now.kept).map(|now| now.id)
    } else {
        None
    };
    drop(interrupt);
    #[cfg(unix)]
    drop(terminate);
    #[cfg(unix)]
    drop(quit);
    if let Some(task) = update_check {
        task.abort();
    }
    if let Some(task) = following {
        task.abort();
    }
    // The session ends its own way (its background work closed), on its thread or in this one.
    let drained = match &threaded {
        Some(threaded) => threaded.close_thread().await,
        None => {
            if let Some(ending) = ending.take() {
                ending.await;
            }
            true
        }
    };
    terminal.borrow_mut().take();
    let mut code = code;
    let fatal = fatal.borrow_mut().take();
    if let Some(why) = &fatal {
        // Unless -p said it already, as its request's error.
        if printing.as_ref().and_then(crate::print::Print::said_error).as_deref() != Some(why.as_str()) {
            io.err.write(&format!("Kumi's session stopped: {why}\n"));
        }
        code = 1;
    }
    // Something the session's thread left running is said by the shutdown, with what this thread leaves (once).
    if !drained && fatal.is_none() {
        io.left_running.set(true);
    }
    if let Some((daw, asked)) = daw_after.get() {
        let mut again = io.clone();
        again.args = if asked { switched_args(&io.args, daw) } else { followed_args(&io.args) };
        return super::reopen(&again).await;
    }
    if update_after.get() {
        let mut again = io.clone();
        again.args = reopened_args(&io.args, going.as_deref());
        super::update_and_reopen(&again).await
    } else {
        Ok(code)
    }
}
/// What `-r` says of a conversation kept in another DAW's place: whose it is, and the command that carries it on there.
fn elsewhere_words(row: &kumi_agent::core::contracts::ConversationSummary, command: &str) -> String {
    let daw = kumi_types::place::Place::parse(&row.place).and_then(|place| place.daw());
    let (app, noun) = daw.and_then(crate::daw::registry::profile).map_or(("another DAW", "project"), |profile| profile.word_pair());
    let title: String = row.title().chars().filter(|c| !c.is_control()).collect();
    format!(
        "“{}” is about {} {app} {noun}: {command} --daw {} -r {} carries it on in {app}.",
        string::head(&title, 60),
        if app.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" },
        daw.map(crate::daw::command_name).unwrap_or_default(),
        row.id
    )
}
/// What Kumi opens again with after an update: the same arguments, but a conversation asked for (`-c`, `-r`) is the
/// one going on as it closed.
fn reopened_args(args: &[String], going: Option<&str>) -> Vec<String> {
    match (crate::config::take_resume(args), going) {
        (Ok((mut rest, Some(_))), Some(id)) => {
            rest.extend(["-r".to_string(), id.to_string()]);
            rest
        }
        _ => args.to_vec(),
    }
}

/// What Kumi opens again with when it follows the producer to the DAW they opened: the same arguments, with no
/// conversation (each DAW's project has its own) and still no DAW asked for, so the start chooses the one open and goes
/// on following.
fn followed_args(args: &[String]) -> Vec<String> {
    crate::config::take_resume(args).map(|(rest, _)| rest).unwrap_or_else(|_| args.to_vec())
}

/// What Kumi opens again with after /daw: the same arguments, with that DAW asked for and no conversation (each DAW's
/// project has its own).
fn switched_args(args: &[String], daw: kumi_types::daw::DawId) -> Vec<String> {
    let rest = crate::config::take_resume(args).map(|(rest, _)| rest).unwrap_or_else(|_| args.to_vec());
    let rest = crate::config::take_daw(&rest, &Env::new()).map(|(rest, _)| rest).unwrap_or(rest);
    ["--daw".to_string(), daw.as_str().to_string()].into_iter().chain(rest).collect()
}

#[cfg(test)]
mod reopen_tests {
    use super::{reopened_args, switched_args};
    use kumi_types::daw::DawId;
    #[test]
    fn opened_again_with_another_daw_kumi_asks_for_it_and_no_conversation() {
        let args = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(switched_args(&args(&[]), DawId::Renoise), args(&["--daw", "renoise"]));
        assert_eq!(switched_args(&args(&["--daw", "reaper", "-r", "night"]), DawId::Ableton), args(&["--daw", "ableton"]));
        assert_eq!(switched_args(&args(&["--daw=renoise", "-c"]), DawId::Reaper), args(&["--daw", "reaper"]));
    }
    #[test]
    fn followed_to_the_daw_opened_kumi_opens_again_with_no_conversation_and_no_daw_asked_for() {
        let args = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(super::followed_args(&args(&[])), args(&[]));
        assert_eq!(super::followed_args(&args(&["-c"])), args(&[]));
        assert_eq!(super::followed_args(&args(&["-r", "night", "drive"])), args(&[]));
    }
    #[test]
    fn opened_again_after_an_update_kumi_carries_on_with_the_conversation_going_on() {
        let args = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(
            reopened_args(&args(&["-r", "night", "drive", "--inference-only"]), Some("mv66")),
            args(&["--inference-only", "-r", "mv66"])
        );
        assert_eq!(reopened_args(&args(&["-c"]), Some("mv66")), args(&["-r", "mv66"]));
        // Not asked for, or nothing kept: as it was.
        assert_eq!(reopened_args(&args(&["--inference-only"]), Some("mv66")), args(&["--inference-only"]));
        assert_eq!(reopened_args(&args(&["-c"]), None), args(&["-c"]));
    }
}
#[cfg(test)]
mod watch_tests {
    use super::*;
    use kumi_agent::core::contracts::{SessionStatus, TurnState};

    /// A session as these tests reach it: whether it's connected (once it's reconnected `connect_on` times), and what's
    /// open. With `shared`, it reads where its integration starts from as it reconnects, as an integration on the
    /// session's own thread would.
    struct Fake {
        reconnects: Cell<u32>,
        connect_on: u32,
        connected: Cell<bool>,
        shared: Option<Arc<Mutex<Option<String>>>>,
        read: RefCell<Vec<Option<String>>>,
        open: Option<String>,
    }
    impl Fake {
        fn new(connect_on: u32) -> Rc<Fake> {
            Rc::new(Fake {
                reconnects: Cell::new(0),
                connect_on,
                connected: Cell::new(false),
                shared: None,
                read: RefCell::default(),
                open: None,
            })
        }
        fn reconnected(&self) {
            if let Some(shared) = &self.shared {
                self.read.borrow_mut().push(shared.lock().unwrap().clone());
            }
            self.reconnects.set(self.reconnects.get() + 1);
            if self.reconnects.get() >= self.connect_on {
                self.connected.set(true);
            }
        }
    }
    #[async_trait(?Send)]
    impl Reconnect for Fake {
        fn connected(&self) -> bool {
            self.connected.get()
        }
        async fn reconnect(&self) -> Result<(), RuntimeError> {
            self.reconnected();
            Ok(())
        }
    }
    #[async_trait(?Send)]
    impl SessionHandle for Fake {
        fn capabilities(&self) -> kumi_agent::core::protocol::Capabilities {
            kumi_agent::core::protocol::Capabilities { reconnect: true, ..Default::default() }
        }
        fn can_show(&self, _: BodyKind) -> bool {
            false
        }
        fn status(&self) -> SessionStatus {
            let connection = if self.connected.get() { ConnectionState::Connected } else { ConnectionState::Disconnected };
            SessionStatus { state: TurnState::Idle, connection, turns: 0, max_turns: None, observation: None }
        }
        fn answering_fallback(&self) -> Option<String> {
            None
        }
        fn library(&self) -> Option<kumi_types::contracts::LibraryStatus> {
            None
        }
        fn open_set(&self) -> Option<String> {
            self.open.clone()
        }
        fn jobs(&self) -> Vec<kumi_agent::core::jobs::JobStatus> {
            vec![]
        }
        fn job(&self, _: u32) -> Option<kumi_agent::core::jobs::JobDetail> {
            None
        }
        fn can_background(&self) -> bool {
            false
        }
        fn models(&self) -> Option<kumi_agent::core::protocol::ModelsView> {
            None
        }
        fn provider_name(&self, id: &str) -> String {
            kumi_agent::core::protocol::provider_name(None, id)
        }
        fn cloud_provider(&self, id: &str) -> Option<kumi_ai::providers::ProviderId> {
            kumi_agent::core::protocol::cloud_provider(None, id)
        }
        fn context_window(&self, _: &str) -> Option<f64> {
            None
        }
        fn listen(&self, _: Rc<dyn Fn(SessionEvent)>) {}
        async fn send(&self, op: kumi_agent::core::protocol::Op) -> Result<kumi_agent::core::protocol::Reply, RuntimeError> {
            use kumi_agent::core::protocol::{Op, Reply};
            match op {
                Op::Reconnect(_) => {
                    self.reconnected();
                    Ok(Reply::Reconnect(()))
                }
                _ => Err(RuntimeError::plain("Not available")),
            }
        }
        fn tell(&self, _: kumi_agent::core::protocol::Op) {}
    }
    async fn watch(connect_on: u32, answers: bool, live_open: bool, hold_ms: u64) -> (u32, Vec<String>, bool) {
        watch_told(connect_on, answers, live_open, hold_ms, false).await
    }
    async fn watch_told(connect_on: u32, answers: bool, live_open: bool, hold_ms: u64, told: bool) -> (u32, Vec<String>, bool) {
        let fake = Fake::new(connect_on);
        let controller = Rc::new(RefCell::new(Some(Rc::downgrade(&fake))));
        let notices = Rc::new(RefCell::new(Vec::new()));
        let emit: Rc<dyn Fn(SessionEvent)> = {
            let notices = notices.clone();
            Rc::new(move |event| {
                if let SessionEvent::Notice { message } = event {
                    notices.borrow_mut().push(message)
                }
            })
        };
        let watching = Rc::new(Cell::new(true));
        let pace = Pace { look_ms: 1, quick_ms: 1, quick_for_ms: 0, retry_ms: 0, tries: 10, looks: 200, hold_ms };
        connect_when_live_answers(
            move || async move { answers },
            move || async move { live_open },
            controller,
            emit,
            watching.clone(),
            told,
            pace,
        )
        .await;
        let notices = notices.borrow().clone();
        (fake.reconnects.get(), notices, watching.get())
    }

    /// What the watch says with several DAWs here (`absent`), for a DAW open as Kumi starts, or opening at the
    /// `opens_at`th look, never answering.
    async fn watch_absent(open: bool, opens_at: u32) -> Vec<String> {
        let fake = Fake::new(u32::MAX);
        let controller = Rc::new(RefCell::new(Some(Rc::downgrade(&fake))));
        let notices = Rc::new(RefCell::new(Vec::new()));
        let emit: Rc<dyn Fn(SessionEvent)> = {
            let notices = notices.clone();
            Rc::new(move |event| {
                if let SessionEvent::Notice { message } = event {
                    notices.borrow_mut().push(message)
                }
            })
        };
        let looked = Rc::new(Cell::new(0u32));
        let absent = Absent {
            words: Rc::from("open one of yours"),
            opened: Rc::new(move || {
                looked.set(looked.get() + 1);
                let open = looked.get() >= opens_at;
                async move { open }.boxed_local()
            }),
        };
        let pace = Pace { look_ms: 1, quick_ms: 1, quick_for_ms: 0, retry_ms: 0, tries: 10, looks: 60, hold_ms: 5 };
        let watching = Rc::new(Cell::new(true));
        connect_when_daw_answers(
            || async { false },
            move || async move { open },
            || async { None },
            live_words(),
            Some(absent),
            controller,
            emit,
            watching,
            false,
            pace,
        )
        .await;
        let notices = notices.borrow().clone();
        notices
    }

    /// The watch at `pace`, with Live open as it starts or not (`open`), its port answering from its `answers_from`th look
    /// on, and the session connecting at its `connect_on`th reconnect: how many looks it had made at each of `at_ms`
    /// (from its start), and the reconnects in all.
    async fn watched(pace: Pace, open: bool, answers_from: usize, connect_on: u32, at_ms: &[u64]) -> (Vec<usize>, u32) {
        let fake = Fake::new(connect_on);
        let controller = Rc::new(RefCell::new(Some(Rc::downgrade(&fake))));
        let emit: Rc<dyn Fn(SessionEvent)> = Rc::new(|_| {});
        let looked = Rc::new(Cell::new(0usize));
        let counter = looked.clone();
        let watch = connect_when_live_answers(
            move || {
                counter.set(counter.get() + 1);
                let answering = counter.get() >= answers_from;
                async move { answering }
            },
            move || async move { open },
            controller,
            emit,
            Rc::new(Cell::new(true)),
            false,
            pace,
        );
        tokio::pin!(watch);
        let (start, mut counts) = (tokio::time::Instant::now(), vec![]);
        for at in at_ms {
            let _ = tokio::time::timeout_at(start + std::time::Duration::from_millis(*at), &mut watch).await;
            counts.push(looked.get());
        }
        (counts, fake.reconnects.get())
    }
    fn pace(look_ms: u64, quick_ms: u64, quick_for_ms: u64, tries: u32) -> Pace {
        Pace { look_ms, quick_ms, quick_for_ms, retry_ms: 60_000, tries, looks: 10_000, hold_ms: 60_000 }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_open_live_not_answering_yet_is_looked_at_quickly_for_a_while_then_at_the_usual_pace() {
        // Open as Kumi starts: every 20 ms for its first 600 ms (about 30 looks), then every 500 ms.
        let (counts, _) = watched(pace(500, 20, 600, 10), true, usize::MAX, u32::MAX, &[550, 1550]).await;
        assert!(counts[0] >= 10, "quickly at first: {} looks in 550 ms", counts[0]);
        assert!(counts[1] - counts[0] <= 4, "then the usual pace: {} more in the next second", counts[1] - counts[0]);
        // Not open, its port not answering: the usual pace from the start.
        let (counts, _) = watched(pace(500, 20, 600, 10), false, usize::MAX, u32::MAX, &[550]).await;
        assert!(counts[0] <= 3, "the usual pace: {} looks in 550 ms", counts[0]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_reconnect_while_looking_quickly_is_tried_again_at_the_look_pace_and_not_against_the_tries() {
        // Its port answers before Live serves through it: three reconnects fail. While looking quickly each next one
        // comes a look's pace later (300 ms), not the retry's (a minute), and one try in all doesn't stop them.
        let (_, reconnects) = watched(pace(300, 20, 5_000, 1), true, 0, 4, &[2_500]).await;
        assert_eq!(reconnects, 4, "connected at the fourth, within the quick looks");
        // No quick looks: as before, one try and then the retry's pace.
        let (_, reconnects) = watched(pace(300, 20, 0, 1), true, 0, 4, &[2_500]).await;
        assert_eq!(reconnects, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_port_answering_from_the_first_look_with_live_not_seen_open_gets_no_quick_tries() {
        // A failure that persists there (a restart told, a stale secret): the retry's pace and the tries, as before.
        let (_, reconnects) = watched(pace(300, 20, 5_000, 1), false, 0, 4, &[2_500]).await;
        assert_eq!(reconnects, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_live_opened_after_kumi_is_looked_at_quickly_once_its_port_begins_to_answer() {
        // Closed as Kumi starts (one DAW here, so no process check meanwhile): its port answers from the third look,
        // the first reconnect fails (Live not serving yet), and the next comes a look's pace later, not a minute.
        let (_, reconnects) = watched(pace(300, 20, 5_000, 10), false, 3, 2, &[2_500]).await;
        assert_eq!(reconnects, 2, "connected at the second try");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn with_several_daws_here_one_not_open_is_said_as_which_to_open() {
        assert_eq!(watch_absent(false, u32::MAX).await, ["open one of yours"], "never opened: nothing more");
        assert_eq!(
            watch_absent(false, 3).await,
            ["open one of yours", live_words().starting, live_words().unreachable],
            "opened later: said as it starts, and how to make it answer once the hold is over"
        );
        assert_eq!(watch_absent(true, 0).await, [live_words().starting, live_words().unreachable], "open as Kumi starts: as before");
    }

    /// What the watch says when the DAW, open as Kumi starts or not (`open`), couldn't start Kumi's bridge: at each
    /// look, the next of `failures` (the last one staying), with a hold of `hold_ms` and Live never answering.
    async fn watch_failing(open: bool, failures: &[Option<&'static str>], hold_ms: u64) -> Vec<String> {
        let fake = Fake::new(u32::MAX);
        let controller = Rc::new(RefCell::new(Some(Rc::downgrade(&fake))));
        let notices = Rc::new(RefCell::new(Vec::new()));
        let emit: Rc<dyn Fn(SessionEvent)> = {
            let notices = notices.clone();
            Rc::new(move |event| {
                if let SessionEvent::Notice { message } = event {
                    notices.borrow_mut().push(message)
                }
            })
        };
        let looks = Rc::new(Cell::new(0usize));
        let failures = failures.to_vec();
        let failure = move || {
            let look = looks.replace(looks.get() + 1);
            let now = failures.get(look).or(failures.last()).copied().flatten().map(str::to_string);
            async move { now }
        };
        let pace = Pace { look_ms: 1, quick_ms: 1, quick_for_ms: 0, retry_ms: 0, tries: 10, looks: 30, hold_ms };
        let watching = Rc::new(Cell::new(true));
        connect_when_daw_answers(
            || async { false },
            move || async move { open },
            failure,
            live_words(),
            None,
            controller,
            emit,
            watching,
            false,
            pace,
        )
        .await;
        let notices = notices.borrow().clone();
        notices
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bridge_live_couldnt_start_is_said_in_place_of_how_to_make_it_answer_each_reason_once() {
        let (held, unsafe_files) = (Some("the port is held"), Some("its files are unsafe"));
        // Found at the third look, before the hold is over: in place of how to make it answer, not beside it.
        assert_eq!(watch_failing(true, &[None, None, held], 60_000).await, [live_words().starting, "the port is held"]);
        assert_eq!(watch_failing(true, &[held], 5).await, [live_words().starting, "the port is held"], "nor after the hold");
        // Each reason once: gone a while (Live starting it again) and back, it isn't said again; a new reason is.
        assert_eq!(
            watch_failing(true, &[held, held, None, held, unsafe_files], 60_000).await,
            [live_words().starting, "the port is held", "its files are unsafe"]
        );
        // Live closed as Kumi starts: how to make it answer at once, as before; then, once it opens, why its bridge
        // couldn't start.
        assert_eq!(watch_failing(false, &[None, None, None, held], 60_000).await, [live_words().unreachable, "the port is held"]);
        // Nothing found: as before.
        assert_eq!(watch_failing(true, &[None], 5).await, [live_words().starting, live_words().unreachable]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn while_looking_quickly_a_failed_start_is_looked_for_at_the_usual_pace() {
        // Open as Kumi starts and not answering: a look every 10 ms for its first 600 ms, but why Live couldn't start the
        // bridge is looked for every 200 ms, the usual pace. A failure is said once it's been seen a while, and a Live
        // just opened may not have logged its own start yet, so quick looks don't make that while shorter.
        let fake = Fake::new(u32::MAX);
        let controller = Rc::new(RefCell::new(Some(Rc::downgrade(&fake))));
        let emit: Rc<dyn Fn(SessionEvent)> = Rc::new(|_| {});
        let (looks, reads) = (Rc::new(Cell::new(0u32)), Rc::new(Cell::new(0u32)));
        let (looked, read) = (looks.clone(), reads.clone());
        let watch = connect_when_daw_answers(
            move || {
                looked.set(looked.get() + 1);
                async { false }
            },
            || async { true },
            move || {
                read.set(read.get() + 1);
                async { None::<String> }
            },
            live_words(),
            None,
            controller,
            emit,
            Rc::new(Cell::new(true)),
            false,
            Pace { look_ms: 200, quick_ms: 10, quick_for_ms: 600, retry_ms: 60_000, tries: 10, looks: 10_000, hold_ms: 60_000 },
        );
        let _ = tokio::time::timeout(std::time::Duration::from_millis(550), watch).await;
        assert!(looks.get() >= 15, "quick looks: {} in 550 ms", looks.get());
        assert!((1..=3).contains(&reads.get()), "looked for at the usual pace: {} times in 550 ms", reads.get());
    }

    /// A screen that takes the DAW handed to it the `takes`th time (busy before that).
    struct Screen {
        handed: RefCell<Vec<kumi_types::daw::DawId>>,
        takes: usize,
    }
    impl Terminal for Screen {
        fn run(&self) -> LocalBoxFuture<'static, i32> {
            async { 0 }.boxed_local()
        }
        fn handle_event(&self, _: SessionEvent) {}
        fn offer_update(&self, _: &str) {}
        fn interrupt(&self) {}
        fn close(&self) -> LocalBoxFuture<'static, i32> {
            async { 0 }.boxed_local()
        }
        fn follow_daw(&self, daw: kumi_types::daw::DawId) -> bool {
            self.handed.borrow_mut().push(daw);
            self.handed.borrow().len() >= self.takes
        }
    }

    /// In tokio's time, paused and stepped from one timer to the next, so how many looks the watch takes in 30 ms doesn't
    /// hang on the computer's clock: Windows' ticks are 15.6 ms, and a busy runner's are later still (#618).
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn kumi_follows_to_the_daw_opened_once_the_screen_can_close() {
        tokio::task::LocalSet::new().run_until(follow_while_not_connected()).await;
    }
    async fn follow_while_not_connected() {
        use kumi_types::daw::DawId;
        let fake = Fake::new(u32::MAX);
        let session: Rc<dyn SessionHandle> = fake.clone();
        let controller = Rc::downgrade(&session);
        let screen = Rc::new(Screen { handed: RefCell::default(), takes: 3 });
        let ui: Rc<dyn Terminal> = screen.clone();
        let terminal = Rc::new(RefCell::new(Some(Rc::downgrade(&ui))));
        let counting = |looks: Rc<Cell<u32>>, follow: Option<DawId>| {
            move || {
                looks.set(looks.get() + 1);
                async move { Looked { open: follow.into_iter().collect(), follow } }
            }
        };
        let looks = Rc::new(Cell::new(0));
        let watch = |look, controller, terminal| follow_the_daw(DawId::Ableton, vec![], look, controller, terminal, 1, 0);
        watch(counting(looks.clone(), Some(DawId::Renoise)), controller.clone(), terminal.clone()).await;
        assert_eq!(*screen.handed.borrow(), [DawId::Renoise; 3], "handed again until the screen takes it");
        assert_eq!(looks.get(), 3);
        // Nothing open instead: nothing handed.
        let looks = Rc::new(Cell::new(0));
        let watching = tokio::task::spawn_local(watch(counting(looks.clone(), None), controller.clone(), terminal.clone()));
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(looks.get() > 1 && screen.handed.borrow().len() == 3, "looked {} times", looks.get());
        watching.abort();
        // Connected: Kumi works with its DAW, and looks for none; the watch ends with the session.
        fake.connected.set(true);
        let looks = Rc::new(Cell::new(0));
        let watching = tokio::task::spawn_local(watch(counting(looks.clone(), Some(DawId::Renoise)), controller, terminal));
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(looks.get() < 30 / CONNECTED_LOOKS + 2, "looked {} times while connected", looks.get());
        assert_eq!(screen.handed.borrow().len(), 3, "nothing handed while connected");
        drop((fake, session));
        tokio::time::timeout(std::time::Duration::from_secs(5), watching).await.expect("the watch ends with the session").unwrap();
    }

    /// The session's own DAW gone a moment (Live restarting) with another open beside it all along: that one is handed
    /// over only once Live has been gone the while given. One opened since is handed over at once.
    #[tokio::test(flavor = "current_thread")]
    async fn a_daw_restarting_isnt_followed_away_from_but_one_opened_since_is_followed_at_once() {
        tokio::task::LocalSet::new().run_until(follow_after_a_restart()).await;
    }
    async fn follow_after_a_restart() {
        use kumi_types::daw::DawId;
        let fake = Fake::new(u32::MAX);
        let session: Rc<dyn SessionHandle> = fake.clone();
        let controller = Rc::downgrade(&session);
        let handed = |beside: Vec<DawId>| {
            let controller = controller.clone();
            async move {
                let screen = Rc::new(Screen { handed: RefCell::default(), takes: 1 });
                let ui: Rc<dyn Terminal> = screen.clone();
                let terminal = Rc::new(RefCell::new(Some(Rc::downgrade(&ui))));
                // Live and `beside` open as Kumi starts, then Live gone, with REAPER open.
                let look = || async { Looked { open: vec![DawId::Reaper], follow: Some(DawId::Reaper) } };
                let began = std::time::Instant::now();
                follow_the_daw(DawId::Ableton, [vec![DawId::Ableton], beside].concat(), look, controller, terminal, 1, 200).await;
                assert_eq!(*screen.handed.borrow(), [DawId::Reaper]);
                began.elapsed()
            }
        };
        let restart = handed(vec![DawId::Reaper]).await;
        assert!(restart >= std::time::Duration::from_millis(200), "REAPER, open beside Live, followed {restart:?} after Live went");
        let opened = handed(vec![]).await;
        assert!(opened < std::time::Duration::from_millis(200), "REAPER, opened since, followed {opened:?} after Live went");
    }

    /// The DAW's first-run setup, with the session reached through its handle: the bridge setup found is where the
    /// session's integration starts from before it reconnects, and what's open is read through the handle.
    #[tokio::test(flavor = "current_thread")]
    async fn setup_hands_the_session_the_bridge_it_found_before_it_reconnects() {
        let shared = Arc::new(Mutex::new(None));
        let fake = Rc::new(Fake {
            reconnects: Cell::new(0),
            connect_on: 0,
            connected: Cell::new(true),
            shared: Some(shared.clone()),
            read: RefCell::default(),
            open: Some("/Sets/Night Drive.als".into()),
        });
        let session: Rc<dyn SessionHandle> = fake.clone();
        let bridge = Rc::new(RefCell::new(None));
        let setup = SessionForSetup { session: Rc::downgrade(&session), bridge: bridge.clone(), shared };
        *bridge.borrow_mut() = Some("/found/bridge.json".to_string());
        setup.reconnect().await.unwrap();
        assert_eq!(*fake.read.borrow(), [Some("/found/bridge.json".to_string())]);
        assert_eq!(setup.open_set().as_deref(), Some("/Sets/Night Drive.als"));
        // The session gone: setup hears so.
        drop((session, fake));
        assert!(setup.reconnect().await.is_err());
        assert_eq!(setup.open_set(), None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn told_to_restart_live_the_watch_says_nothing_else_and_connects_once_live_answers() {
        // Live runs another version of the bridge (right after kumi bridge, the installed one is current): the
        // session has said to restart Live, so the watch never says to choose AbletonMcpBridge, and connects once
        // Live, restarted, answers with the one installed.
        let (reconnects, notices, watching) = watch_told(2, true, true, 0, true).await;
        assert_eq!(reconnects, 2);
        assert_eq!(notices, ["Live answered, so Kumi is connected to it now."]);
        assert!(!watching);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_live_already_answering_is_reconnected_and_tried_again_until_connected() {
        let (reconnects, notices, watching) = watch(3, true, false, 0).await;
        assert_eq!(reconnects, 3, "at once, then again while Live answers and the session isn't connected");
        assert_eq!(notices, [live_words().unreachable, "Live answered, so Kumi is connected to it now."]);
        assert!(!watching);
        // A Live that answers but never connects gets a bounded number of tries.
        let (reconnects, _, _) = watch(u32::MAX, true, false, 0).await;
        assert_eq!(reconnects, 10);
        // A Live that never answers isn't asked at all.
        assert_eq!(watch(1, false, false, 0).await.0, 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_open_live_that_is_still_starting_isnt_called_unreachable() {
        // First-run setup has just opened Live: Kumi says it's waiting, and it connects within the hold.
        let (reconnects, notices, watching) = watch(1, true, true, 60_000).await;
        assert_eq!((reconnects, watching), (1, false));
        assert_eq!(notices, [live_words().starting, "Live answered, so Kumi is connected to it now."]);
        // An open Live that doesn't answer (AbletonMcpBridge not chosen, say): how to fix it, once the hold is over.
        let (_, notices, _) = watch(1, false, true, 20).await;
        assert_eq!(notices, [live_words().starting, live_words().unreachable]);
        // A Live that isn't open is said at once.
        let (_, notices, _) = watch(1, false, false, 60_000).await;
        assert_eq!(notices, [live_words().unreachable]);
    }
}
