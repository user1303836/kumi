//! What a front end and the session say to each other. A front end makes requests: each is a struct in [`op`], which
//! travels as an [`Op`] and is answered by its own [`Reply`] (`session.op(op::Undo { id: None })` gives back the
//! change undone). The session sends its events ([`SessionEvent`]), and says what it can do ([`Capabilities`]). An `Op`
//! is written as the session's events are, a field left out when it's None: `{"type":"undo"}`.
//!
//! A front end holds a [`SessionHandle`]: [`InProcess`] for the session in this process, which answers each request
//! itself ([`Session::answer`]), or the threaded one for a session on a thread of its own. A front end that asks only
//! this way can have its session anywhere else.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
    task::Context,
};

use async_trait::async_trait;
use futures::{future::LocalBoxFuture, task::noop_waker, FutureExt};
use kumi_common::abort::Signal;
use serde::{Deserialize, Serialize};

use crate::core::contracts::*;
use crate::core::jobs::{JobDetail, JobStatus};
use crate::core::palette::{Gathered, PaletteListed, PaletteView};
use crate::core::search_memory::SearchMemoryStatus;
use crate::core::session::Session;
use kumi_ai::{
    auth::openai_codex::DevicePrompt,
    control::{ChatGptSignIn, CurrentModel, DefaultModel, LocalStatus, ModelController, ProviderStatus},
    providers::{
        models::{ApiKeyCheck, ModelInfo, ServiceTier},
        Effort, ProviderId,
    },
};
use kumi_library::map::MapData;
use kumi_listening::{
    music::learning::Music,
    slots::{Said, SlotsContext},
};
use kumi_types::contracts::*;
use kumi_types::errors::RuntimeError;

/// The most a message the producer sends holds, in bytes: a paste of 2,000 lines (a log, a lyric sheet) fits. With the
/// observation and the answer's reads it still fits the kernel's default budget (400 KB), which clears earlier exchanges
/// to make room, and a saved conversation keeps it with its answer (the last exchange, up to 1 MB). A front end says so
/// before sending more, and the session refuses it.
pub const MAX_MESSAGE: usize = 256 * 1024;

/// A size as a message's limit is said: KB, or MB from one.
pub fn size_words(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// What a message past [`MAX_MESSAGE`] is told.
pub fn too_long_words(bytes: usize) -> String {
    format!(
        "This message is {}, and one message takes up to {}: send part of it.",
        size_words(bytes as u64),
        size_words(MAX_MESSAGE as u64)
    )
}

/// What a session can do, so a front end offers only that. A session's stay as they are while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub attachments: bool,
    pub steer: bool,
    pub aside: bool,
    pub reconnect: bool,
    pub conversations: bool,
    pub resume_conversation: bool,
    pub watch: bool,
    pub memory: bool,
    pub library: bool,
    pub taste: bool,
    pub forget_taste: bool,
    pub forget: bool,
    pub change_note: bool,
    pub recipes: bool,
    pub instant: bool,
    pub run_recipe: bool,
    pub forget_recipe: bool,
    pub techniques: bool,
    pub forget_technique: bool,
    pub answer_technique: bool,
    pub goal: bool,
    pub stop_goal: bool,
    pub stop_loop: bool,
    pub goal_status: bool,
    pub lessons: bool,
    pub forget_lesson: bool,
    pub stop_daw: bool,
    pub daw_message: bool,
    pub jobs: bool,
    pub palette: bool,
    pub device_tree: bool,
    pub clip_view: bool,
    pub session_strip: bool,
    pub arrangement_strip: bool,
    pub reconfigure: bool,
    pub music: bool,
    pub map: bool,
    pub slots: bool,
    /// Choosing a model and signing in (/model, /effort, /fast, /login, /logout).
    pub models: bool,
    /// Native audio generation and transcription settings, independent of chat models.
    #[serde(default)]
    pub audio_models: bool,
    pub take_back: bool,
    /// Not a thing it can do but what its DAW is: one Kumi only reads. The menu then leaves out what changes it (/undo,
    /// /goal, /loop), and the session refuses those if they're typed.
    pub reads_only: bool,
}

/// A request a front end makes, by its struct in [`op`]: it travels as an [`Op`], and its answer is a [`Reply`].
pub trait Request: Into<Op> {
    type Reply;
    /// This request's own answer, out of the session's; None when the session answered another request.
    fn answer(reply: Reply) -> Option<Self::Reply>;
    /// The session's answer to this request as it travels: `value`, in this request's own [`Reply`].
    fn reply(value: Self::Reply) -> Reply;
}

/// Words that never show: a key. Its Debug says only that it's hidden; on the wire it's itself, as its request needs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

/// The models as a front end shows them, read at once: the one chosen now, whether `/fast` is on, and the fallback.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelsView {
    pub current: CurrentModel,
    /// `/fast` is on (the setting, whether or not this model has a faster tier).
    pub fast: bool,
    /// The model that carries on while the chosen one's plan limit lasts or its provider is down.
    pub fallback: Option<String>,
    /// The model servers on this computer, by id and name: a provider's name is a server's own.
    pub servers: Vec<(String, String)>,
}

/// Each request: its struct in [`op`] (whose doc is the request's), its [`Op`] and [`Reply`] variants, and its
/// [`Request`] impl, from one table.
macro_rules! requests {
    ($($(#[doc = $doc:literal])* $name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? } -> $reply:ty;)*) => {
        /// The requests a front end makes, each by itself.
        pub mod op {
            use super::*;
            $(
                $(#[doc = $doc])*
                #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
                #[serde(rename_all = "camelCase")]
                pub struct $name {
                    $($(#[$attr])* pub $field: $ty,)*
                }
            )*
        }
        /// A request as it travels.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "kebab-case")]
        pub enum Op {
            $($name(op::$name),)*
        }
        /// The session's answer to a request, by the request's name.
        #[derive(Debug)]
        pub enum Reply {
            $($name($reply),)*
        }
        impl Op {
            /// Every request's name, as its struct in [`op`] is called.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($name)),*];
            /// This request's name, as its struct in [`op`] is called.
            pub fn name(&self) -> &'static str {
                match self {
                    $(Op::$name(_) => stringify!($name),)*
                }
            }
        }
        $(
            impl From<op::$name> for Op {
                fn from(request: op::$name) -> Op {
                    Op::$name(request)
                }
            }
            impl Request for op::$name {
                type Reply = $reply;
                fn answer(reply: Reply) -> Option<$reply> {
                    match reply {
                        Reply::$name(reply) => Some(reply),
                        _ => None,
                    }
                }
                fn reply(value: $reply) -> Reply {
                    Reply::$name(value)
                }
            }
        )*
    };
}

requests! {
    /// Start: reach the DAW and read the project open in it.
    Start {} -> ();
    /// A message for the model: what the producer pinned is "this" in it, and the files they added go with it.
    Submit {
        input: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned: Option<PinnedNode>,
        attachments: Vec<Attachment>,
        /// What the message names with `@`, in the order it names them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        references: Vec<Reference>,
    } -> ();
    /// What the producer can name with `@`, best first for `query` (what they've typed after it), at most `limit`.
    References { query: String, limit: u32 } -> Vec<crate::core::references::Candidate>;
    /// More from the producer for the answer under way, entering it at its next step (a "steer" event says when):
    /// false when no answer is at a point to take it.
    Steer { text: String } -> bool;
    /// A side question about the conversation (/btw), answered without tools and never kept in it: the answer. Its words
    /// come as they're written, as `aside` events with its `id`, and [`op::StopAside`] stops it.
    Aside { id: u32, question: String } -> String;
    StopAside { id: u32 } -> ();
    /// Stop the answer under way.
    Cancel {} -> ();
    /// End the session.
    Close {} -> ();
    /// Undo one of Kumi's changes (the latest undoable one without `id`); not during a turn. The change as it now
    /// stands, or None with nothing to undo (an error event says why).
    Undo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    } -> Option<ChangeRecord>;
    /// The conversation's requests that can be taken back, newest first, each with its changes as HISTORY has them.
    TakeBackPlan {} -> Vec<Requested>;
    /// Take back the request asked at `to` (its `at`) and each after it, undoing their changes newest first until an
    /// undo fails; not during a turn.
    TakeBack { to: i64 } -> TakenBack;
    Refresh {} -> ();
    /// Start afresh; this conversation stays kept.
    NewConversation {} -> ();
    /// A fresh bridge to the DAW, carrying the conversation over.
    Reconnect {} -> ();
    /// The model changed: the next turn or refresh builds the kernel afresh, carrying the conversation on.
    Reconfigure {} -> ();
    /// A fixed phrase ("tempo 124"), run with no model call: what changed, or None when the message isn't one.
    Instant { text: String } -> Option<InstantOutcome>;
    /// The producer picked one of the options Kumi offered, with a key.
    Pick { pick: Picked } -> ();
    /// The open project's kept conversations, newest first.
    Conversations {} -> Vec<ConversationSummary>;
    /// Every project's kept conversations, newest first.
    AllConversations {} -> Vec<ConversationSummary>;
    /// What the producer's word names among the kept conversations: an id, the start of one, or a name.
    FindConversation { word: String } -> ConversationMatch;
    /// Carry on a kept conversation instead of this one: false when it's gone.
    ResumeConversation { id: String } -> bool;
    /// The producer's name for a kept conversation, or for this one without `id`; None takes it away.
    RenameConversation {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    } -> bool;
    PinConversation { id: String, pinned: bool } -> bool;
    /// A kept conversation goes for good (never this one): false when it wasn't kept.
    DeleteConversation { id: String } -> bool;
    /// A copy of this conversation to carry on in: its id, or None with nothing to copy yet. With `before` (a request's
    /// `at`, from `TakeBackPlan`), the copy is the conversation as it stood just before that request.
    ForkConversation {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<i64>,
    } -> Option<String>;
    /// The producer's answer to `set-asked`.
    AnswerSet { choice: SetChoice } -> ();
    ConversationNow {} -> Option<ConversationNow>;
    /// A kept conversation's words, for a look before going back to it.
    ConversationLines { id: String } -> Vec<TranscriptLine>;
    /// This conversation, to export: None before its first answer.
    ConversationToExport {} -> Option<ConversationToExport>;
    /// What Kumi remembers now: about the producer, and about the open project once it's saved.
    Memory {} -> Option<MemoryView>;
    /// Producer-authored decisions. Only an explicit front-end action can write them.
    Decisions { words: String } -> String;
    /// Save the current project's discussion as a study, or read one locally.
    KeepStudy {} -> ();
    ReadStudy { #[serde(default, skip_serializing_if = "Option::is_none")] id: Option<String> } -> String;
    /// What Kumi's searches remember: None without its database.
    Remembered {} -> Option<SearchMemoryStatus>;
    /// What Kumi learned from the producer's own projects, a line each.
    Taste {} -> Vec<KeptLine>;
    ForgetTaste { id: String } -> bool;
    /// Forget a note: the note, or None when there's none by that id.
    Forget { id: String } -> Option<MemoryNote>;
    /// Change a note's words, or pin it: the note as changed, or None when there's none by that id.
    ChangeNote { id: String, change: NoteChange } -> Option<MemoryNote>;
    /// The saved recipes, most recently used first.
    Recipes {} -> Vec<RecipeSummary>;
    /// A pin as a recipe's blanks take it now.
    PinForRecipe { pin: PinnedNode } -> Option<PinnedNode>;
    /// Run a recipe now, with no model, `with` a value for each blank: what it did.
    RunRecipe { name: String, with: JsonObject } -> RecipeOutcome;
    ForgetRecipe { name: String } -> bool;
    Techniques {} -> Vec<TechniqueSummary>;
    ForgetTechnique { id: String } -> bool;
    /// The producer's answer to the technique Kumi offered: false when none was waiting.
    AnswerTechnique { keep: bool } -> bool;
    /// What Kumi learned matching sounds, newest first.
    Lessons {} -> Vec<LessonEntry>;
    ForgetLesson { id: String } -> bool;
    /// /goal: pursue one, with what to reach, or pick a paused one up without.
    Goal {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    } -> ();
    StopGoal {} -> bool;
    /// End a sound-match search, running or paused, keeping its best.
    StopLoop {} -> bool;
    /// Stop the DAW playing and recording, any time, even during a turn: false when it couldn't.
    StopDaw {} -> bool;
    /// A short line in the DAW's own window, any time: false when it couldn't.
    DawMessage { text: String } -> bool;
    /// Whether the DAW is recording: None when it can't say.
    DawRecording {} -> Option<bool>;
    /// Stop a running job: false when it isn't running.
    StopJob { id: u32 } -> bool;
    /// Run a job that ended again: the new job's number, or why it can't.
    RunJobAgain { id: u32 } -> Result<u32, String>;
    /// The answer's steps at work away from the DAW go on as a job: its number, or why nothing moved.
    Background {} -> Result<u32, String>;
    /// Carry on with a job that ended whose request needs it: false when it can't now.
    CarryOn { job: u32 } -> bool;
    /// The session's palette, with its files: None before one is made or chosen.
    Palette {} -> Option<PaletteView>;
    /// Sounds or songs gathered into the palette: what happened, in words.
    PaletteGather { files: Vec<Gathered> } -> String;
    /// A file out of the palette, by its path, size and modification time: whether it had it.
    PaletteRemove { path: String, size: i64, mtime: i64 } -> bool;
    /// /palette and its words: its answer, in words.
    PaletteCommand { words: String } -> String;
    /// Every palette, the latest changed first: what `/palette use` offers.
    PaletteNames {} -> Vec<PaletteListed>;
    /// /music: what Kumi knows of the producer's music and how learning it goes, and (before they add a folder) the
    /// usual place it found songs in.
    Music {} -> MusicView;
    /// The folders Kumi learns the producer's music from.
    MusicFolders {} -> Vec<String>;
    /// /music add: learn from these folders from now on, the producer having agreed; or why it can't.
    LearnMusic { folders: Vec<String> } -> Result<(), String>;
    /// /music remove: learn from these folders alone from now on; or why it can't.
    SetMusicFolders { folders: Vec<String> } -> Result<(), String>;
    /// /music pause (`held`) and resume.
    HoldMusic { held: bool } -> ();
    /// /music forget: everything Kumi learned of the producer's music; or why it couldn't.
    ForgetMusic {} -> Result<(), String>;
    /// /map: the producer's sounds and songs on their maps, read afresh.
    Map {} -> MapData;
    /// /map: the key the maps would be read under now. The same key as a map read before: that map is the same.
    MapKey {} -> String;
    /// /map's more like these: the sounds nearest any of these files by how they sound (each one's turn in order, the
    /// files left out), at most `limit`; or why there are none.
    MapNear { paths: Vec<String>, limit: u32 } -> Result<Vec<String>, String>;
    /// /slots and its words: what it says. What's under way comes as `slots-progress` events with its `id`, and
    /// [`op::StopSlots`] stops it.
    Slots { id: u32, words: String } -> Said;
    StopSlots { id: u32 } -> ();
    /// Reads only saved settings and credential presence; never fetches usage or billing.
    AudioStatus {} -> kumi_ai::audio::Status;
    ConfigureAudio { config: kumi_ai::audio::Config } -> ();
    SaveMireloKey { key: Secret } -> serde_json::Value;
    /// Confirms the disclosed paid use with an existing key; opening settings alone does not acknowledge it.
    AcknowledgeMirelo {} -> serde_json::Value;
    RemoveMireloKey {} -> ();
    SaveLocalAudioKey { task: kumi_ai::audio::Task, key: Secret } -> ();
    /// The providers Kumi can sign in to, and how each is signed in now.
    Providers {} -> Vec<ProviderStatus>;
    /// The model servers on this computer, and whether each runs.
    LocalModels {} -> Vec<LocalStatus>;
    /// With no model chosen, the first a signed-in provider or a running server offers, chosen: None with one chosen
    /// already, or none to choose.
    ChooseDefault {} -> Option<DefaultModel>;
    /// A provider's models (`refresh`: read afresh, not what this session listed).
    Models { provider: String, refresh: bool } -> Vec<ModelInfo>;
    /// The model to talk to from the next message: what to say of it (one that can only talk, say).
    ChooseModel { model: String } -> Option<String>;
    /// How hard the model thinks: None, its own default.
    SetEffort {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Effort>,
    } -> ();
    /// `/fast`: the model's faster tier on or off; None when turning it on and the model has none.
    SetFast { on: bool } -> Option<ServiceTier>;
    /// The model that carries on while the chosen one can't (None: none), from the next message.
    SetFallback {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    } -> ();
    /// A provider's key, checked, and kept when it works: what the check said.
    SaveKey { provider: ProviderId, key: Secret } -> ApiKeyCheck;
    /// Signed out of a provider: whether there was a sign-in to take away.
    SignOut { provider: ProviderId } -> bool;
    /// Sign in to ChatGPT, in the browser or (`by_code`) with a code to type. Its address or code comes as a `sign-in`
    /// event with its `id`, and [`op::StopSignIn`] stops it.
    SignInChatgpt { id: u32, by_code: bool } -> ();
    StopSignIn { id: u32 } -> ();
    /// The saved model, when its provider's own list no longer shows it: what to say ("ChatGPT no longer offers
    /// gpt-5.5 to your sign-in"), or None.
    MissingModel {} -> Option<String>;
    /// The producer began a message: the chosen model's sign-in and connection are made ready while they type
    /// ([`ModelController::warm`]). Nothing comes of it that anyone sees.
    Warm {} -> ();
    /// A body for FOCUS (while connected).
    FocusBody { request: BodyRequest } -> Option<FocusBody>;
}

/// The session as a front end has it: the state it shows (answered at once), and its requests.
#[async_trait(?Send)]
pub trait SessionHandle {
    fn capabilities(&self) -> Capabilities;
    /// Whether FOCUS can show this kind of body (while connected).
    fn can_show(&self, kind: BodyKind) -> bool;
    fn status(&self) -> SessionStatus;
    /// The fallback model answering for the producer's now (`<provider>/<model>`); None while theirs does.
    fn answering_fallback(&self) -> Option<String>;
    fn library(&self) -> Option<LibraryStatus>;
    /// The saved project open in the DAW, by its file, once the session has read it.
    fn open_set(&self) -> Option<String>;
    /// The background jobs, oldest first, and one with its steps and report.
    fn jobs(&self) -> Vec<JobStatus>;
    fn job(&self, id: u32) -> Option<JobDetail>;
    /// The job asked for last isn't shown any more (its panel closed).
    fn unwatch_job(&self) {}
    /// Whether ctrl-b has a step to move right now.
    fn can_background(&self) -> bool;
    /// The models as the screen shows them; None where there's no model to choose (`kumi -p`'s).
    fn models(&self) -> Option<ModelsView>;
    /// A provider's name as the producer knows it: a model server's own name for one.
    fn provider_name(&self, id: &str) -> String;
    /// The cloud provider `id` names (an error's or a model's provider), unless it's a model server's.
    fn cloud_provider(&self, id: &str) -> Option<ProviderId>;
    /// The tokens `model` reads at once, as its provider's list (or its server) says: the context meter's whole.
    fn context_window(&self, model: &str) -> Option<f64>;
    /// Where what the session says between its replies goes (an aside's words).
    fn listen(&self, on_event: Rc<dyn Fn(SessionEvent)>);
    /// A request, answered.
    async fn send(&self, op: Op) -> Result<Reply, RuntimeError>;
    /// A request whose answer nobody waits for: sent now, its answer dropped (and any error with it).
    fn tell(&self, op: Op);
}

impl<'a> dyn SessionHandle + 'a {
    /// A request, answered with its own reply.
    pub async fn op<R: Request>(&self, request: R) -> Result<R::Reply, RuntimeError> {
        R::answer(self.send(request.into()).await?).ok_or_else(|| RuntimeError::plain("The session answered another request."))
    }
}

/// A part of the session a request is answered from (its music, its map, its slots), or why it can't be.
pub fn part<T>(part: Option<T>) -> Result<T, RuntimeError> {
    part.ok_or_else(|| RuntimeError::plain("Not available"))
}

/// What /music shows, read from the producer's music: before they add a folder, the usual place songs were found in,
/// looked for off Kumi's thread.
pub async fn music_view(music: &Rc<Music>) -> MusicView {
    let found = match music.folders().is_empty() {
        true => {
            let (places, skip) = (music.places(), music.skipping());
            tokio::task::spawn_blocking(move || kumi_listening::music::folders::found_in(places, &skip())).await.ok().flatten()
        }
        false => None,
    };
    MusicView { status: music.status(), agreed: music.agreed(), held: music.held(), found }
}

/// A session in this process: each request goes to [`Session::answer`], and the state it shows is read from it as it's
/// asked for.
pub struct InProcess {
    this: Weak<InProcess>,
    session: Rc<Session>,
    side: Rc<HandleSide>,
}

/// The handle's side of a session in this process, whatever answers its requests (`InProcess` a session's, a test its
/// own): who hears what's said between replies, and what stops each aside, /slots request and ChatGPT sign-in under way,
/// by its id.
pub struct HandleSide {
    this: Weak<HandleSide>,
    on_event: RefCell<Option<Rc<dyn Fn(SessionEvent)>>>,
    closed: Cell<bool>,
    /// The asides under way, by id, and what stops each.
    asides: RefCell<HashMap<u32, Signal>>,
    /// The same for /slots' fetches and checks.
    slots: RefCell<HashMap<u32, Signal>>,
    /// And for ChatGPT's sign-ins.
    sign_ins: RefCell<HashMap<u32, Signal>>,
}

impl HandleSide {
    pub fn new() -> Rc<HandleSide> {
        Rc::new_cyclic(|this| HandleSide {
            this: this.clone(),
            on_event: RefCell::new(None),
            closed: Cell::new(false),
            asides: RefCell::new(HashMap::new()),
            slots: RefCell::new(HashMap::new()),
            sign_ins: RefCell::new(HashMap::new()),
        })
    }
    /// Where what's said between replies goes: [`SessionHandle::listen`]'s.
    pub fn listen(&self, on_event: Rc<dyn Fn(SessionEvent)>) {
        *self.on_event.borrow_mut() = Some(on_event);
    }
    /// Says `event` to whoever listens.
    pub fn emit(&self, event: SessionEvent) {
        let on_event = self.on_event.borrow().clone();
        if let Some(on_event) = on_event {
            on_event(event);
        }
    }
    /// [`op::Aside`], which `ask` asks given where its words go (`aside` events with `id`) and what stops it.
    pub async fn aside<F>(&self, id: u32, ask: impl FnOnce(OnText, Signal) -> F) -> Result<String, RuntimeError>
    where
        F: std::future::Future<Output = Result<String, RuntimeError>>,
    {
        // A stop that came first left its signal stopped: the aside ends at once.
        let signal = under_way(&self.asides, id);
        let this = self.this.clone();
        let on_text: OnText = Rc::new(move |text: &str| {
            if let Some(this) = this.upgrade() {
                this.emit(SessionEvent::Aside { id, text: text.into() });
            }
        });
        let answer = ask(on_text, signal).await;
        self.asides.borrow_mut().remove(&id);
        answer
    }
    /// [`op::StopAside`]: before its aside starts too, which takes the stopped signal up as it starts (an id is never used
    /// again, so what a late stop leaves is harmless).
    pub fn stop_aside(&self, id: u32) {
        under_way(&self.asides, id).cancel();
    }
    /// [`op::Slots`] from the session's slots: what's under way comes as `slots-progress` events with `id`.
    pub async fn slots(&self, id: u32, words: &str, context: &SlotsContext) -> Said {
        // As an aside's: a stop that came first left its signal stopped.
        let signal = under_way(&self.slots, id);
        let this = self.this.clone();
        let progress = move |line: String| {
            if let Some(this) = this.upgrade() {
                this.emit(SessionEvent::SlotsProgress { id, line });
            }
        };
        let said = kumi_listening::slots::command(words, context, &progress, signal).await;
        self.slots.borrow_mut().remove(&id);
        said
    }
    /// [`op::StopSlots`].
    pub fn stop_slots(&self, id: u32) {
        under_way(&self.slots, id).cancel();
    }
    /// [`op::SignInChatgpt`] through the session's model controls: its address or code comes as a `sign-in` event with
    /// `id`.
    pub async fn sign_in_chatgpt(&self, id: u32, by_code: bool, models: &dyn ModelController) -> Result<(), RuntimeError> {
        // As an aside's: a stop that came first left its signal stopped.
        let signal = under_way(&self.sign_ins, id);
        let this = self.this.clone();
        let said = move |url: Option<String>, code: Option<DevicePrompt>| {
            if let Some(this) = this.upgrade() {
                this.emit(SessionEvent::SignIn { id, url, code });
            }
        };
        let how = if by_code {
            ChatGptSignIn::Device { signal, on_code: Rc::new(move |code| said(None, Some(code))) }
        } else {
            ChatGptSignIn::Browser { signal, on_url: Rc::new(move |url| said(Some(url), None)) }
        };
        let signed = models.sign_in_chatgpt(how).await;
        self.sign_ins.borrow_mut().remove(&id);
        signed
    }
    /// [`op::StopSignIn`].
    pub fn stop_sign_in(&self, id: u32) {
        under_way(&self.sign_ins, id).cancel();
    }
    /// These requests have their own signals, independent of the turn the session stops as it closes.
    fn close(&self) {
        self.closed.set(true);
        self.on_event.take();
        for requests in [&self.asides, &self.slots, &self.sign_ins] {
            for signal in requests.take().into_values() {
                signal.cancel();
            }
        }
    }
}

/// What stops the request `id`: made as it starts, or as a stop comes before it.
fn under_way(signals: &RefCell<HashMap<u32, Signal>>, id: u32) -> Signal {
    signals.borrow_mut().entry(id).or_insert_with(Signal::new).clone()
}

/// [`SessionHandle::tell`]'s timing, for any handle in this process: `answering` goes as far as it goes at once (all of
/// it, for what a session does at once), then the rest in a task of its own.
pub fn tell_now(mut answering: LocalBoxFuture<'static, ()>) {
    if answering.as_mut().poll(&mut Context::from_waker(&noop_waker())).is_pending() {
        tokio::task::spawn_local(answering);
    }
}

/// The models as a front end shows them, from the session's model controls: None where there's no model to choose.
pub fn models_view(models: Option<Rc<dyn ModelController>>) -> Option<ModelsView> {
    let models = models?;
    Some(ModelsView { current: models.current(), fast: models.fast_enabled(), fallback: models.fallback(), servers: models.server_names() })
}

/// A provider's name as the producer knows it: the session's model controls know a model server's own name; without
/// them, the providers' table's.
pub fn provider_name(models: Option<Rc<dyn ModelController>>, id: &str) -> String {
    match models {
        Some(models) => models.provider_name(id),
        None => ProviderId::parse(id).map_or_else(|| id.into(), |provider| provider.row().name.into()),
    }
}

/// The cloud provider `id` names, unless the session's model controls know it as a model server's.
pub fn cloud_provider(models: Option<Rc<dyn ModelController>>, id: &str) -> Option<ProviderId> {
    match models {
        Some(models) => models.cloud_provider(id),
        None => ProviderId::parse(id),
    }
}

/// The model requests (signing in among them), answered from a session's model controls as `InProcess` answers them:
/// "Not available" for a session with none. None for any other request.
pub async fn models_answer(op: &Op, models: Option<Rc<dyn ModelController>>, side: &HandleSide) -> Option<Result<Reply, RuntimeError>> {
    let controls = || part(models.clone());
    // Each answers its own request (its type picks the reply), as `Session::answer`'s arms do.
    Some(match op {
        Op::Providers(request) => answered(request.clone(), |op::Providers {}| async move { controls()?.providers().await }).await,
        Op::LocalModels(request) => answered(request.clone(), |op::LocalModels {}| async move { Ok(controls()?.local().await) }).await,
        Op::ChooseDefault(request) => {
            answered(request.clone(), |op::ChooseDefault {}| async move { controls()?.choose_default().await }).await
        }
        Op::Models(request) => {
            answered(request.clone(), |op::Models { provider, refresh }| async move { controls()?.models(&provider, refresh).await }).await
        }
        Op::ChooseModel(request) => {
            answered(request.clone(), |op::ChooseModel { model }| async move { controls()?.choose(&model).await }).await
        }
        Op::SetEffort(request) => {
            answered(request.clone(), |op::SetEffort { effort }| async move { controls()?.set_effort(effort).await }).await
        }
        Op::SetFast(request) => answered(request.clone(), |op::SetFast { on }| async move { controls()?.set_fast(on).await }).await,
        Op::SetFallback(request) => {
            answered(request.clone(), |op::SetFallback { model }| async move { controls()?.set_fallback(model.as_deref()).await }).await
        }
        Op::SaveKey(request) => {
            answered(request.clone(), |op::SaveKey { provider, key }| async move { controls()?.save_key(provider, &key.0, None).await })
                .await
        }
        Op::SignOut(request) => {
            answered(request.clone(), |op::SignOut { provider }| async move { controls()?.sign_out(provider).await }).await
        }
        Op::SignInChatgpt(request) => {
            answered(
                request.clone(),
                |op::SignInChatgpt { id, by_code }| async move { side.sign_in_chatgpt(id, by_code, &*controls()?).await },
            )
            .await
        }
        Op::MissingModel(request) => {
            answered(request.clone(), |op::MissingModel {}| async move { Ok(kumi_ai::control::missing_model(&*controls()?).await) }).await
        }
        Op::Warm(request) => answered(request.clone(), |op::Warm {}| async move { Ok(controls()?.warm().await) }).await,
        _ => return None,
    })
}

/// The tokens `model` reads at once, as the session's model controls say.
pub fn context_window(models: Option<Rc<dyn ModelController>>, model: &str) -> Option<f64> {
    models?.context_window(model)
}

impl InProcess {
    pub fn new(session: Rc<Session>) -> Rc<InProcess> {
        Rc::new_cyclic(|this| InProcess { this: this.clone(), session, side: HandleSide::new() })
    }
    async fn serve(&self, op: Op) -> Result<Reply, RuntimeError> {
        self.session.answer(op, &self.side).await
    }
}

/// `request`'s reply, which `answering` gives from the request itself. Its type picks the reply, so an arm can only answer
/// its own request: `Op::Undo(request)` answered with a `RenameConversation`'s closure doesn't build.
async fn answered<R, F>(request: R, answering: impl FnOnce(R) -> F) -> Result<Reply, RuntimeError>
where
    R: Request,
    F: std::future::Future<Output = Result<R::Reply, RuntimeError>>,
{
    Ok(R::reply(answering(request).await?))
}

/// The session answers its requests itself.
impl Session {
    /// Answers `op`. Every request has its arm here, so a new one doesn't build until the session answers it.
    pub async fn answer(&self, op: Op, side: &HandleSide) -> Result<Reply, RuntimeError> {
        let session = self;
        // A posted request can first run after the session has closed. Starting a job then
        // would miss the shutdown interrupt, and a queued edit could outlive its window.
        // After the last save, the terminal still reads the conversation id for the resume hint
        // and for restarting after an update.
        if side.closed.get() && !matches!(op, Op::Close(_) | Op::ConversationNow(_)) {
            return Err(RuntimeError::plain("Kumi's session has ended"));
        }
        match op {
            Op::AudioStatus(request) => {
                answered(request, |op::AudioStatus {}| async move {
                    session
                        .audio_service()
                        .ok_or_else(|| RuntimeError::plain("Audio models aren't available in this session."))?
                        .status()
                        .await
                })
                .await
            }
            Op::ConfigureAudio(request) => {
                answered(request, |op::ConfigureAudio { config }| async move {
                    session
                        .audio_service()
                        .ok_or_else(|| RuntimeError::plain("Audio models aren't available in this session."))?
                        .configure(config)
                        .await
                })
                .await
            }
            Op::SaveMireloKey(request) => {
                answered(request, |op::SaveMireloKey { key }| async move {
                    session
                        .audio_service()
                        .ok_or_else(|| RuntimeError::plain("Audio models aren't available in this session."))?
                        .save_mirelo_key(&key.0, &kumi_common::abort::timeout(20_000))
                        .await
                })
                .await
            }
            Op::AcknowledgeMirelo(request) => {
                answered(request, |op::AcknowledgeMirelo {}| async move {
                    session
                        .audio_service()
                        .ok_or_else(|| RuntimeError::plain("Audio models aren't available in this session."))?
                        .acknowledge_mirelo(&kumi_common::abort::timeout(20_000))
                        .await
                })
                .await
            }
            Op::RemoveMireloKey(request) => {
                answered(request, |op::RemoveMireloKey {}| async move {
                    session
                        .audio_service()
                        .ok_or_else(|| RuntimeError::plain("Audio models aren't available in this session."))?
                        .remove_mirelo_key()
                        .await
                })
                .await
            }
            Op::SaveLocalAudioKey(request) => {
                answered(request, |op::SaveLocalAudioKey { task, key }| async move {
                    session
                        .audio_service()
                        .ok_or_else(|| RuntimeError::plain("Audio models aren't available in this session."))?
                        .save_local_key(task, &key.0)
                        .await
                })
                .await
            }
            Op::Start(request) => answered(request, |op::Start {}| async move { session.start().await }).await,
            // Only a message with references takes the controller's way for them, so a session's calls stay as they were.
            Op::Submit(request) => {
                answered(request, |op::Submit { input, pinned, attachments, references }| async move {
                    if !references.is_empty() {
                        session.submit_with_references(&input, pinned, attachments, references).await
                    } else if attachments.is_empty() {
                        session.submit(&input, pinned).await
                    } else {
                        session.submit_with(&input, pinned, attachments).await
                    }
                })
                .await
            }
            Op::References(request) => {
                answered(request, |op::References { query, limit }| async move { session.references(&query, limit).await }).await
            }
            Op::Steer(request) => answered(request, |op::Steer { text }| async move { Ok(session.steer(&text)) }).await,
            Op::Aside(request) => {
                answered(request, |op::Aside { id, question }| async move {
                    side.aside(id, |on_text, signal| session.aside(&question, on_text, Some(signal))).await
                })
                .await
            }
            Op::StopAside(request) => answered(request, |op::StopAside { id }| async move { Ok(side.stop_aside(id)) }).await,
            Op::Cancel(request) => answered(request, |op::Cancel {}| async move { session.cancel().await }).await,
            Op::Close(request) => {
                side.close();
                answered(request, |op::Close {}| async move { session.close().await }).await
            }
            Op::Undo(request) => answered(request, |op::Undo { id }| async move { session.undo(id.as_deref()).await }).await,
            Op::TakeBackPlan(request) => answered(request, |op::TakeBackPlan {}| async move { session.take_back_plan().await }).await,
            Op::TakeBack(request) => answered(request, |op::TakeBack { to }| async move { session.take_back(to).await }).await,
            Op::Refresh(request) => answered(request, |op::Refresh {}| async move { session.refresh().await }).await,
            Op::NewConversation(request) => {
                answered(request, |op::NewConversation {}| async move { session.new_conversation().await }).await
            }
            Op::Reconnect(request) => answered(request, |op::Reconnect {}| async move { session.reconnect().await }).await,
            Op::Reconfigure(request) => answered(request, |op::Reconfigure {}| async move { session.reconfigure().await }).await,
            Op::Instant(request) => answered(request, |op::Instant { text }| async move { session.instant(&text).await }).await,
            Op::Pick(request) => answered(request, |op::Pick { pick }| async move { Ok(session.picked(pick)) }).await,
            Op::Conversations(request) => answered(request, |op::Conversations {}| async move { session.conversations().await }).await,
            Op::AllConversations(request) => {
                answered(request, |op::AllConversations {}| async move { session.all_conversations().await }).await
            }
            Op::FindConversation(request) => {
                answered(request, |op::FindConversation { word }| async move { session.find_conversation(&word).await }).await
            }
            Op::ResumeConversation(request) => {
                answered(request, |op::ResumeConversation { id }| async move { session.resume_conversation(&id).await }).await
            }
            Op::RenameConversation(request) => {
                answered(request, |op::RenameConversation { id, name }| async move {
                    session.rename_conversation(id.as_deref(), name.as_deref()).await
                })
                .await
            }
            Op::PinConversation(request) => {
                answered(request, |op::PinConversation { id, pinned }| async move { session.pin_conversation(&id, pinned).await }).await
            }
            Op::DeleteConversation(request) => {
                answered(request, |op::DeleteConversation { id }| async move { session.delete_conversation(&id).await }).await
            }
            Op::ForkConversation(request) => {
                answered(request, |op::ForkConversation { name, before }| async move {
                    match before {
                        Some(before) => session.fork_conversation_before(name.as_deref(), before).await,
                        None => session.fork_conversation(name.as_deref()).await,
                    }
                })
                .await
            }
            Op::AnswerSet(request) => answered(request, |op::AnswerSet { choice }| async move { session.answer_set(choice).await }).await,
            Op::ConversationNow(request) => {
                answered(request, |op::ConversationNow {}| async move { Ok(session.conversation_now().await) }).await
            }
            Op::ConversationLines(request) => {
                answered(request, |op::ConversationLines { id }| async move { session.conversation_lines(&id).await }).await
            }
            Op::ConversationToExport(request) => {
                answered(request, |op::ConversationToExport {}| async move { Ok(session.conversation_to_export().await) }).await
            }
            Op::Memory(request) => answered(request, |op::Memory {}| async move { session.memory().await }).await,
            Op::Decisions(request) => answered(request, |op::Decisions { words }| async move { session.decisions(&words).await }).await,
            Op::KeepStudy(request) => answered(request, |op::KeepStudy {}| async move { session.keep_conversation_study().await }).await,
            Op::ReadStudy(request) => {
                answered(request, |op::ReadStudy { id }| async move { session.read_study(id.as_deref()).await }).await
            }
            Op::Remembered(request) => answered(request, |op::Remembered {}| async move { Ok(session.remembered().await) }).await,
            Op::Taste(request) => answered(request, |op::Taste {}| async move { session.taste().await }).await,
            Op::ForgetTaste(request) => answered(request, |op::ForgetTaste { id }| async move { session.forget_taste(&id).await }).await,
            Op::Forget(request) => answered(request, |op::Forget { id }| async move { session.forget(&id).await }).await,
            Op::ChangeNote(request) => {
                answered(request, |op::ChangeNote { id, change }| async move { session.change_note(&id, change).await }).await
            }
            Op::Recipes(request) => answered(request, |op::Recipes {}| async move { session.recipes().await }).await,
            Op::PinForRecipe(request) => {
                answered(request, |op::PinForRecipe { pin }| async move { Ok(session.pin_for_recipe(&pin)) }).await
            }
            Op::RunRecipe(request) => {
                answered(request, |op::RunRecipe { name, with }| async move { session.run_recipe(&name, with).await }).await
            }
            Op::ForgetRecipe(request) => {
                answered(request, |op::ForgetRecipe { name }| async move { session.forget_recipe(&name).await }).await
            }
            Op::Techniques(request) => answered(request, |op::Techniques {}| async move { session.techniques().await }).await,
            Op::ForgetTechnique(request) => {
                answered(request, |op::ForgetTechnique { id }| async move { session.forget_technique(&id).await }).await
            }
            Op::AnswerTechnique(request) => {
                answered(request, |op::AnswerTechnique { keep }| async move { session.answer_technique(keep).await }).await
            }
            Op::Lessons(request) => answered(request, |op::Lessons {}| async move { session.lessons().await }).await,
            Op::ForgetLesson(request) => answered(request, |op::ForgetLesson { id }| async move { session.forget_lesson(&id).await }).await,
            Op::Goal(request) => answered(request, |op::Goal { text }| async move { session.goal(text.as_deref()).await }).await,
            Op::StopGoal(request) => answered(request, |op::StopGoal {}| async move { session.stop_goal().await }).await,
            Op::StopLoop(request) => answered(request, |op::StopLoop {}| async move { session.stop_loop().await }).await,
            Op::StopDaw(request) => answered(request, |op::StopDaw {}| async move { session.stop_live().await }).await,
            Op::DawMessage(request) => answered(request, |op::DawMessage { text }| async move { session.daw_message(&text).await }).await,
            Op::DawRecording(request) => answered(request, |op::DawRecording {}| async move { session.daw_recording().await }).await,
            Op::StopJob(request) => answered(request, |op::StopJob { id }| async move { Ok(session.stop_job(id)) }).await,
            Op::RunJobAgain(request) => answered(request, |op::RunJobAgain { id }| async move { Ok(session.run_job_again(id)) }).await,
            Op::Background(request) => answered(request, |op::Background {}| async move { Ok(session.background()) }).await,
            Op::CarryOn(request) => answered(request, |op::CarryOn { job }| async move { Ok(session.carry_on(job)) }).await,
            Op::Palette(request) => answered(request, |op::Palette {}| async move { session.palette().await }).await,
            Op::PaletteGather(request) => {
                answered(request, |op::PaletteGather { files }| async move { session.palette_gather(files).await }).await
            }
            Op::PaletteRemove(request) => {
                answered(request, |op::PaletteRemove { path, size, mtime }| async move { session.palette_remove(&path, size, mtime).await })
                    .await
            }
            Op::PaletteCommand(request) => {
                answered(request, |op::PaletteCommand { words }| async move { session.palette_command(&words).await }).await
            }
            Op::PaletteNames(request) => answered(request, |op::PaletteNames {}| async move { session.palette_names().await }).await,
            Op::Music(request) => answered(request, |op::Music {}| async move { Ok(music_view(&part(session.music())?).await) }).await,
            Op::MusicFolders(request) => answered(request, |op::MusicFolders {}| async move { Ok(part(session.music())?.folders()) }).await,
            Op::LearnMusic(request) => {
                answered(request, |op::LearnMusic { folders }| async move { Ok(part(session.music())?.learn(folders)) }).await
            }
            Op::SetMusicFolders(request) => {
                answered(request, |op::SetMusicFolders { folders }| async move { Ok(part(session.music())?.set_folders(Some(folders))) })
                    .await
            }
            Op::HoldMusic(request) => {
                answered(request, |op::HoldMusic { held }| async move { Ok(part(session.music())?.hold(held)) }).await
            }
            Op::ForgetMusic(request) => {
                answered(request, |op::ForgetMusic {}| async move { Ok(part(session.music())?.forget().await) }).await
            }
            Op::Map(request) => answered(request, |op::Map {}| async move { Ok(part(session.map_loader())?().await) }).await,
            Op::MapKey(request) => answered(request, |op::MapKey {}| async move { Ok(part(session.map_keyer())?().await) }).await,
            Op::MapNear(request) => {
                answered(
                    request,
                    |op::MapNear { paths, limit }| async move { Ok(part(session.map_nearer())?(paths, limit as usize).await) },
                )
                .await
            }
            Op::Slots(request) => {
                answered(
                    request,
                    |op::Slots { id, words }| async move { Ok(side.slots(id, &words, &*part(session.slots_context())?).await) },
                )
                .await
            }
            Op::StopSlots(request) => answered(request, |op::StopSlots { id }| async move { Ok(side.stop_slots(id)) }).await,
            op @ (Op::Providers(_)
            | Op::LocalModels(_)
            | Op::ChooseDefault(_)
            | Op::Models(_)
            | Op::ChooseModel(_)
            | Op::SetEffort(_)
            | Op::SetFast(_)
            | Op::SetFallback(_)
            | Op::SaveKey(_)
            | Op::SignOut(_)
            | Op::SignInChatgpt(_)
            | Op::MissingModel(_)) => {
                // If this list and models_answer's ever part ways, a request the controls don't answer is "Not available", not a
                // panic.
                models_answer(&op, session.model_controls(), side).await.unwrap_or_else(|| Err(RuntimeError::plain("Not available")))
            }
            Op::StopSignIn(request) => answered(request, |op::StopSignIn { id }| async move { Ok(side.stop_sign_in(id)) }).await,
            Op::Warm(request) => answered(request, |op::Warm {}| async move { Ok(session.warm().await) }).await,
            Op::FocusBody(request) => {
                answered(request, |op::FocusBody { request }| async move { session.focus_body(&request).await }).await
            }
        }
    }
}

#[async_trait(?Send)]
impl SessionHandle for InProcess {
    fn capabilities(&self) -> Capabilities {
        self.session.capabilities()
    }
    fn can_show(&self, kind: BodyKind) -> bool {
        self.session.can_show(kind)
    }
    fn status(&self) -> SessionStatus {
        self.session.status()
    }
    fn answering_fallback(&self) -> Option<String> {
        self.session.answering_fallback()
    }
    fn library(&self) -> Option<LibraryStatus> {
        self.session.library()
    }
    fn open_set(&self) -> Option<String> {
        self.session.open_set()
    }
    fn jobs(&self) -> Vec<JobStatus> {
        self.session.jobs()
    }
    fn job(&self, id: u32) -> Option<JobDetail> {
        self.session.job(id)
    }
    fn can_background(&self) -> bool {
        self.session.can_background()
    }
    fn models(&self) -> Option<ModelsView> {
        models_view(self.session.model_controls())
    }
    fn provider_name(&self, id: &str) -> String {
        provider_name(self.session.model_controls(), id)
    }
    fn cloud_provider(&self, id: &str) -> Option<ProviderId> {
        cloud_provider(self.session.model_controls(), id)
    }
    fn context_window(&self, model: &str) -> Option<f64> {
        context_window(self.session.model_controls(), model)
    }
    fn listen(&self, on_event: Rc<dyn Fn(SessionEvent)>) {
        self.side.listen(on_event);
    }
    async fn send(&self, op: Op) -> Result<Reply, RuntimeError> {
        self.serve(op).await
    }
    fn tell(&self, op: Op) {
        let Some(this) = self.this.upgrade() else { return };
        tell_now(
            async move {
                let _ = this.serve(op).await;
            }
            .boxed_local(),
        );
    }
}
