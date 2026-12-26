use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use async_trait::async_trait;
use futures::future::LocalBoxFuture;
use kumi_common::abort::Signal;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::evolve::Knob;
use crate::core::goal::GoalStatus;
use crate::core::match_run::MatchStatus;
pub use crate::core::view::*;
use kumi_types::contracts::*;
use kumi_types::daw::{DawId, DawProfile};
use kumi_types::errors::{FailureKind, RuntimeError};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum KernelEvent {
    Text {
        text: String,
    },
    /// A piece of the model's reasoning summary, as it streams: the app shows its latest line as a headline while the
    /// model thinks. It's never the answer: not in the answer's text, nor in what the model reads again.
    Reasoning {
        text: String,
    },
    /// One model call's own tokens, once it finished (a turn's add up in its result): the app's context meter, for the
    /// model that answered.
    Usage(Usage),
    /// The model began writing a call (a plan, say); "tool-start" follows once it runs.
    ToolInput {
        id: String,
        name: String,
    },
    ToolStart {
        id: String,
        name: String,
    },
    ToolEnd {
        id: String,
        name: String,
        is_error: bool,
        elapsed_ms: u64,
    },
    /// Guidance accepted mid-turn; it entered the conversation at a model boundary.
    Steer {
        text: String,
    },
    /// A model call failed in a way worth trying again: why, how long Kumi waits first (the turn can
    /// still be stopped meanwhile), and what it waits for when that isn't a busy provider.
    Retry {
        reason: String,
        wait_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait: Option<WaitFor>,
        /// What refused the call on the way, when that's what it waits out as offline: a certificate (TLS) or a
        /// proxy. The wait is the same; the words say which.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cause: Option<kumi_net::cause::NetCause>,
        /// A proxy `cause` that isn't answering (its address refused, its name not found) rather than one that answered
        /// no: the words say to start it again.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        proxy_down: bool,
    },
    /// Another model answers from here: the producer's fallback, while their model can't (why: its plan's
    /// limit, an outage), or their own model back again (`back`).
    ModelSwitch {
        model: String,
        reason: String,
        #[serde(default)]
        back: bool,
    },
}

/// What a long wait for a model is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WaitFor {
    /// A plan's usage limit to reset: the answer carries on then.
    Limit,
    /// The connection to come back.
    Offline,
}

/// "max-steps": the model kept calling tools past the per-turn step bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StopReason {
    Completed,
    Cancelled,
    MaxSteps,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnResult {
    pub stop_reason: StopReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// A kernel's settled conversation as plain JSON; opaque outside the kernel that made it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KernelCheckpoint {
    pub version: u32,
    pub messages: Vec<Value>,
    /// The model that wrote it ("<provider>/<model>"; a provider alone in older saves). Reasoning is
    /// the writer's own: another model continues from a portable copy (words, tool calls, results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// The instructions and tools it was made with, as a fingerprint: some models' reasoning is bound to them too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptRole {
    User,
    Assistant,
}

/// A line of a conversation as the producer saw it; an answer's line names the tools it called.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptLine {
    pub role: TranscriptRole,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
}

/// `(event: KernelEvent) => void`: a turn's listener. One that fails (threw, in the TypeScript) ends the turn.
pub type KernelEmit = Rc<dyn Fn(KernelEvent) -> Result<(), RuntimeError>>;
/// `(text: string) => void`: words as they stream.
pub type OnText = Rc<dyn Fn(&str)>;

/// Per-attempt context for one producer request. The input is the remaining byte budget and
/// the destination model. An empty result sends no extra context.
pub type DecisionSource = Rc<dyn Fn(usize, String) -> LocalBoxFuture<'static, String>>;

fn absent() -> RuntimeError {
    RuntimeError::plain("Not available")
}

/// Optional methods (`checkpoint?()` and so on) have a `has_…` flag, false by default, that says
/// whether this kernel offers them.
#[async_trait(?Send)]
pub trait Kernel {
    async fn run(&self, input: &str, signal: Signal, emit: KernelEmit) -> Result<TurnResult, RuntimeError>;
    /// `run` with pictures the model sees beside the words.
    async fn run_with(&self, input: &str, pictures: Vec<Picture>, signal: Signal, emit: KernelEmit) -> Result<TurnResult, RuntimeError> {
        let _ = pictures;
        self.run(input, signal, emit).await
    }
    /// Only kernels that can keep this out of checkpoints and logs should consume the source.
    async fn run_with_decisions(
        &self,
        input: &str,
        pictures: Vec<Picture>,
        signal: Signal,
        emit: KernelEmit,
        _decisions: DecisionSource,
    ) -> Result<TurnResult, RuntimeError> {
        self.run_with(input, pictures, signal, emit).await
    }
    async fn close(&self);
    fn has_checkpoint(&self) -> bool {
        false
    }
    /// The settled conversation, so a kernel with other tools can carry it on.
    fn checkpoint(&self) -> Result<KernelCheckpoint, RuntimeError> {
        Err(absent())
    }
    /// The messages the last turn settled into the conversation, in order, as they went in (none when it left none, or
    /// one is under way): the session log keeps each, where the checkpoint keeps what the budget leaves of them.
    fn last_turn(&self) -> Vec<Value> {
        Vec::new()
    }
    /// The provider stopped mid-answer at its output limit. The conversation still
    /// contains the words it returned, but they aren't a complete project report.
    fn last_answer_truncated(&self) -> bool {
        false
    }
    fn has_transcript(&self) -> bool {
        false
    }
    /// The settled conversation's words, for showing a resumed conversation.
    fn transcript(&self) -> Vec<TranscriptLine> {
        Vec::new()
    }
    fn has_steer(&self) -> bool {
        false
    }
    /// Guidance for the turn under way, entering at its next step; false when no turn can take it.
    fn steer(&self, text: &str) -> bool {
        let _ = text;
        false
    }
    fn has_aside(&self) -> bool {
        false
    }
    /// A side question about the conversation so far, answered without tools and never kept in it.
    async fn aside(&self, question: &str, signal: Signal, on_text: OnText) -> Result<String, RuntimeError> {
        let _ = (question, signal, on_text);
        Err(absent())
    }
    /// The fallback model answering while the producer's can't (`<provider>/<model>`); None while theirs does.
    fn answering_fallback(&self) -> Option<String> {
        None
    }
    /// The DAW the conversation is about, for the words the kernel's own notes use; Live's until it's told.
    fn set_profile(&self, profile: DawProfile) {
        let _ = profile;
    }
    /// The producer began a message: the connection the next request will go on is readied meanwhile, with this
    /// conversation's identity (ChatGPT's WebSocket). Nothing is sent, said or kept.
    async fn warm(&self) {}
}

#[derive(Clone)]
pub struct KernelOptions {
    pub instructions: String,
    pub tools: Vec<Rc<dyn KernelTool>>,
    pub signal: Signal,
    /// Continue this conversation instead of starting empty.
    pub checkpoint: Option<KernelCheckpoint>,
    /// The conversation's own id, which stays the same across restarts: the provider keeps its prompt
    /// cache for it.
    pub conversation: Option<String>,
}

pub type KernelFactory = Rc<dyn Fn(KernelOptions) -> LocalBoxFuture<'static, Result<Rc<dyn Kernel>, RuntimeError>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Error,
}

/// Why Live is disconnected: it went away (closed or crashed), Kumi's bridge to it dropped, or Live is
/// still running and opening another Set, which Kumi asked for (`AskedSet`) or not (`Set`). A Set
/// opening reloads Live's Remote Script, so Kumi loses Live for a moment however it happens (#188).
/// `Busy`: Live is running and its Remote Script still listening, only too slow to answer (a big Set's
/// changes, Live's own undo of a big step, a job left running in it): the request carries on once it
/// answers (#256).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisconnectCause {
    Live,
    Bridge,
    Set,
    AskedSet,
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnState {
    Idle,
    Running,
    Cancelling,
    Closed,
}

/// The project an observation is about, as the DAW knows it: which DAW, its durable id once saved, its name, its file,
/// when it was last saved, and the DAW's identity for it while it stays open. Names are data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectIdentity {
    pub daw: DawId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_identity: Option<String>,
}

/// The saved Set an observation is about (an opaque id), so its conversation can be kept between sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRef {
    pub id: String,
    pub name: String,
}

#[derive(Clone)]
pub struct Observation {
    /// What the conversation is about (the open Set in this Live session). A new key starts a new conversation. Not a durable project ID.
    pub key: String,
    /// Changes that keep the conversation, such as the tool catalog: the kernel is rebuilt with the same history.
    pub revision: Option<String>,
    pub label: String,
    pub context: String,
    pub instructions: String,
    pub tools: Vec<Rc<dyn KernelTool>>,
    /// The saved Set this is about (an opaque id), so its conversation can be kept between sessions.
    pub project: Option<ProjectRef>,
    /// Live's identity for the open Set: it holds while the Set stays open in this run of Live, through a Kumi restart
    /// and a new conversation (an unsaved Set's goal is kept by it). None when Live wasn't read.
    pub set: Option<String>,
    /// The Set's track names, when all of them were read (names are data).
    pub tracks: Option<Vec<String>>,
    /// When the saved Set's file was last written: a later time means the producer saved it.
    pub saved_at: Option<f64>,
    /// The project as the DAW knows it, its name for the app to show; None when the DAW wasn't read.
    pub identity: Option<ProjectIdentity>,
    /// The DAW's own epoch for the state this observation read, taken with it (an own bridge's from the same snapshot,
    /// Live's from the same look), so a project switch after the look can't be taken for the looked state, as a second
    /// read would. None when the DAW wasn't read.
    pub native_epoch: Option<String>,
}

/// A conversation, kept between sessions: `changes` are what Kumi changed during it (for HISTORY),
/// `first` the producer's first request and `turns` how many they made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedConversation {
    pub saved_at: i64,
    pub checkpoint: KernelCheckpoint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<ChangeRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<u32>,
}

/// A kept conversation, as /resume lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: String,
    pub saved_at: i64,
    pub first: String,
    pub turns: u32,
    /// From a store: its place's latest. From a session: the conversation going on now.
    pub current: bool,
    /// Where it's kept: its Set's place (a saved Set's project id, or "unsaved").
    #[serde(default)]
    pub place: String,
    /// The producer's name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its Set's name, when Kumi has seen the Set saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    /// Kept however old it gets.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// The conversation it was copied from: a fork, or one carried on in another Set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// When it began (ms since the epoch).
    #[serde(default)]
    pub created: i64,
    /// It came from a file (kumi import), or is a copy of one: its earlier words are the file's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
}

impl ConversationSummary {
    /// What it's called: the producer's name for it, else its first request.
    pub fn title(&self) -> String {
        crate::core::conversations::title(self.name.as_deref(), &self.first)
    }
}

/// What the producer's word for a conversation (`kumi -r`, /resume) names among the kept ones.
#[derive(Debug, Clone, PartialEq)]
pub enum ConversationMatch {
    One(ConversationSummary),
    /// More than one fits, newest first: the producer picks.
    Several(Vec<ConversationSummary>),
    /// One Kumi kept once and has let go.
    Gone,
    None,
}

/// What a DAW and a place in it are called when the integration doesn't say.
pub const DAW_WORDS: (&str, &str) = DawProfile::UNKNOWN.word_pair();

/// Whether this Kumi has a conversation to itself, or another Kumi that's still open has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    Ours,
    Taken,
}

/// The conversation going on now: its id and what it's called, whether it's kept yet, and whether this run made a request
/// in it or took it up (the exit names it then).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationNow {
    pub id: String,
    pub title: String,
    pub kept: bool,
    pub touched: bool,
}

/// The conversation going on now as an export reads it: its id, what it's called, its Set's name, when it began (0 when
/// it isn't kept yet), what was said up to its last answer, and what the producer calls the DAW and a place in it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationToExport {
    pub id: String,
    pub title: String,
    pub set: Option<String>,
    pub created: i64,
    pub conversation: SavedConversation,
    pub words: (&'static str, &'static str),
}

/// The conversation the producer chose belongs to another Set than the open one: Kumi asks what to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAsk {
    pub id: String,
    pub title: String,
    /// Its Set's name, when Kumi has seen that Set saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    /// The open Set's name; none for one not saved yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// What the producer calls the DAW and a place in it ("Live", "Set").
    pub daw: String,
    pub noun: String,
    /// Kumi can't open places in this DAW: the producer opens it, and the conversation carries on there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
}

/// The producer's answer when a conversation belongs to another Set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetChoice {
    /// Open its Set in the DAW, and carry on there.
    Open,
    /// Carry it on in the open Set, as a copy.
    Copy,
    /// Leave it: the open Set's own conversation goes on.
    Cancel,
}

/// The conversation a place carries on with: its id and the conversation itself.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentConversation {
    pub id: String,
    pub conversation: SavedConversation,
}

/// Each Set's conversations. `place` is a saved Set's project id, or "unsaved" for Sets without a
/// file (their conversations move to the Set's own place when it's first saved). The one saved last
/// is the place's current conversation, until the place starts afresh.
#[async_trait(?Send)]
pub trait ConversationStore {
    /// The conversation `place` carries on with, if any.
    async fn current(&self, place: &str) -> Result<Option<CurrentConversation>, RuntimeError>;
    async fn load(&self, place: &str, id: &str) -> Result<Option<SavedConversation>, RuntimeError>;
    /// Keep `id` as `place`'s current conversation. A place keeps its 20 newest, and others while they're pinned or
    /// were used lately.
    async fn save(&self, place: &str, id: &str, conversation: &SavedConversation) -> Result<(), RuntimeError>;
    /// `place` starts afresh; its conversations stay listed.
    async fn fresh(&self, place: &str) -> Result<(), RuntimeError>;
    /// Kept conversation `id` is `place`'s current one from here, as it's kept: nothing in it changes.
    async fn set_current(&self, place: &str, id: &str) -> Result<(), RuntimeError> {
        let _ = (place, id);
        Ok(())
    }
    /// `place`'s conversations, newest first.
    async fn list(&self, place: &str) -> Result<Vec<ConversationSummary>, RuntimeError>;
    /// A conversation moves with its Set (an unsaved Set's, when the Set is first saved).
    async fn move_conversation(&self, id: &str, from: &str, to: &str) -> Result<(), RuntimeError>;
    /// What a saved place is called, by the DAW it's in: kept beside its conversations, so a list can name it.
    async fn note_place(&self, place: &str, daw: DawId, name: &str) -> Result<(), RuntimeError> {
        let _ = (place, daw, name);
        Ok(())
    }
    /// Exchanges in every place's kept conversations that hold at least `needed` of `words`
    /// (lowercase), most words first, then newest; at most `limit`. `skip` (place, id) is left out:
    /// the conversation going on now.
    async fn search(
        &self,
        words: &[String],
        needed: usize,
        limit: usize,
        skip: Option<(&str, &str)>,
    ) -> Result<Vec<FoundExchange>, RuntimeError> {
        let _ = (words, needed, limit, skip);
        Ok(vec![])
    }
    /// Every place's conversations, newest first.
    async fn all(&self) -> Result<Vec<ConversationSummary>, RuntimeError> {
        Ok(vec![])
    }
    /// What `word` names: a conversation's id, the start of one (4 characters or more), or the producer's name for it.
    async fn find(&self, word: &str) -> Result<ConversationMatch, RuntimeError> {
        let _ = word;
        Ok(ConversationMatch::None)
    }
    /// An id no kept conversation has.
    async fn new_id(&self) -> String {
        crate::core::conversations::new_conversation_id(kumi_common::time::now_ms())
    }
    /// The producer's name for a kept conversation (None takes it away); false when it isn't kept.
    async fn rename(&self, place: &str, id: &str, name: Option<&str>) -> Result<bool, RuntimeError> {
        let _ = (place, id, name);
        Ok(false)
    }
    /// A pinned conversation is kept however old it gets; false when it isn't kept.
    async fn pin(&self, place: &str, id: &str, pinned: bool) -> Result<bool, RuntimeError> {
        let _ = (place, id, pinned);
        Ok(false)
    }
    /// The conversation goes for good; false when it wasn't kept.
    async fn delete(&self, place: &str, id: &str) -> Result<bool, RuntimeError> {
        let _ = (place, id);
        Ok(false)
    }
    /// Keep `conversation` as a new one, `id`, in `place` (the place's current), with the producer's name for it and the
    /// conversation it was copied from, when it has them: all there by the time it's listed.
    async fn create(
        &self,
        place: &str,
        id: &str,
        conversation: &SavedConversation,
        name: Option<&str>,
        from: Option<&str>,
    ) -> Result<(), RuntimeError> {
        let _ = (name, from);
        self.save(place, id, conversation).await
    }
    /// This Kumi takes the conversation, unless another Kumi that's still open has it.
    fn claim(&self, place: &str, id: &str) -> Claim {
        let _ = (place, id);
        Claim::Ours
    }
    /// This Kumi is done with the conversation (it took another, or is closing).
    fn release(&self, place: &str, id: &str) {
        let _ = (place, id);
    }
}

/// An earlier exchange a search found: where and when, what the producer said, and Kumi's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundExchange {
    pub place: String,
    /// The Set's name, when Kumi has seen it saved.
    pub set: Option<String>,
    pub conversation: String,
    pub saved_at: i64,
    pub said: String,
    pub answer: String,
    /// The tools Kumi used in its answer, in order.
    pub tools: Vec<String>,
    /// How many of the searched words it holds.
    pub matched: usize,
}

/// What `observe` is told besides the signal.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ObserveHints {
    /// Keep this look passive, including any work it starts in the background. Do not stamp
    /// missing identities into the project or apply recovery changes.
    pub read_only: bool,
    /// What the producer pointed at; it's checked against Live and given to the model.
    pub pinned: Option<PinnedNode>,
    /// The same answer goes on (a match run's next round): its counts carry on.
    pub continuing: Option<bool>,
    /// What the message names with `@` in the project, in its order: each is checked and described as the pin is, and
    /// one the project no longer has is said to be gone.
    pub references: Vec<PinnedNode>,
    /// The look lists the DAW's other tracks too (Live's returns and Main), after its tracks: Kumi for Hermes's look, so
    /// an approval names Main and FOCUS's Main is one the look shows. Off for Kumi's own look, whose reads stay as they are.
    pub every_track: bool,
}

/// Why a guarded undo ([`Integration::guarded_undo`]) wasn't asked of the DAW: `changed_since` (a value changed since
/// Kumi set it, can't be read, or Kumi kept nothing to check it by), in plain words without a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRefusal {
    pub code: &'static str,
    pub reason: String,
}

/// What a guarded undo would do now ([`Integration::undo_preview`]): each value as it is and as the undo would put it,
/// in the DAW's own words, and the refusal it would meet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoPreview {
    pub text: String,
    pub refusal: Option<UndoRefusal>,
}

/// Optional methods (`undo?()` and so on) have a `has_…` flag, which the profile's capabilities answer by default.
#[async_trait(?Send)]
pub trait Integration {
    /// The DAW this drives, its words and what it can ever do; no DAW known by default.
    fn profile(&self) -> &DawProfile {
        &DawProfile::UNKNOWN
    }
    async fn start(&self, signal: Signal) -> Result<(), RuntimeError>;
    /// What's in Live now; `pinned` (what the producer pointed at) is checked against it and given to the model.
    async fn observe(&self, signal: Signal, hints: Option<ObserveHints>) -> Result<Observation, RuntimeError>;
    /// Read-only structured observations for an explicitly studied project. A DAW can add
    /// its own routing, devices and saved-document facts. Never pass partial scans as complete.
    async fn study_facts(
        &self,
        observation: &Observation,
        _saved_revision: Option<&str>,
        _signal: Signal,
    ) -> Vec<crate::core::study::Capture> {
        vec![crate::core::study::Capture::tracks(observation)]
    }
    /// What of the project the producer can name with `@`, from what was last read, with at most a bounded read more
    /// (the devices of the tracks an observation widens). None by default.
    async fn reference_candidates(&self, signal: Signal) -> Result<Vec<crate::core::references::Candidate>, RuntimeError> {
        let _ = signal;
        Ok(vec![])
    }
    async fn close(&self) -> Result<(), RuntimeError>;
    /// Resolves once no tool call is still at work in the app (a stopped answer's, putting it back): a stopped answer
    /// ends only then, so the next one doesn't run beside it.
    async fn settled(&self) {}
    /// The producer's words came into the answer under way (a steer): what it changes from here may be theirs.
    fn steered(&self) {}
    /// Words the integration adds at the end of the system text, read again each time the model's session is made:
    /// Live's say what Willington's bindings allow, as their switch stands now. `offered` says whether the model has a
    /// tool by a name. None by default.
    fn instructions_addendum(&self, offered: &dyn Fn(&str) -> bool) -> String {
        let _ = offered;
        String::new()
    }
    /// The conversation the turns from here belong to: what's kept for a conversation (the devices it made) is this one's.
    fn conversation(&self, id: &str) {
        let _ = id;
    }
    /// Tools a background job may use, which never wait on Live (make_device writes its file and doesn't wait for
    /// Live's Browser to list it).
    fn worker_tools(&self) -> Vec<Rc<dyn KernelTool>> {
        Vec::new()
    }
    fn has_undo(&self) -> bool {
        self.profile().caps.undo
    }
    /// Undo one of Kumi's changes (the latest undoable one when `id` is omitted).
    async fn undo(&self, id: Option<&str>, signal: Signal) -> Result<ChangeRecord, RuntimeError> {
        let _ = (id, signal);
        Err(absent())
    }
    /// [`Integration::undo`] of the change `id` for a host whose policy guards undo (`HostPolicy::guards_undo`): a value
    /// Kumi set is read again right before the DAW is asked, and the undo refused when it's changed since. `Ok(Err)` is
    /// that refusal: nothing was asked of the DAW and nothing changed. An integration that keeps nothing to check by
    /// undoes as `undo` does.
    async fn guarded_undo(&self, id: &str, signal: Signal) -> Result<Result<ChangeRecord, UndoRefusal>, RuntimeError> {
        self.undo(Some(id), signal).await.map(Ok)
    }
    /// What [`Integration::guarded_undo`] of the change `id` would do now, read fresh: each value as it is and as the
    /// undo would put it, or why it won't. None when the integration keeps nothing to say it by.
    async fn undo_preview(&self, id: &str, signal: Signal) -> Result<Option<UndoPreview>, RuntimeError> {
        let _ = (id, signal);
        Ok(None)
    }
    /// The open Set's fingerprint, for what Kumi logs of the producer's reactions: its name, tempo, meter and scale,
    /// the roles its tracks play, its devices and the words in its track names. None before Kumi has read the Set.
    fn fingerprint(&self) -> Option<Value> {
        None
    }
    /// The first time at or after `since` (ms) that Live was heard playing (the producer's playing, or Kumi's own
    /// listens, which play through Main), for whether they heard one of Kumi's changes. None if it hasn't played since.
    fn first_heard(&self, since: i64) -> Option<i64> {
        let _ = since;
        None
    }
    fn has_audio_file(&self) -> bool {
        self.profile().caps.audio_file
    }
    /// The audio file behind something in the Set the model names (a clip, say); None when it isn't one.
    async fn audio_file(&self, named: &str, signal: Signal) -> Result<Option<String>, RuntimeError> {
        let _ = (named, signal);
        Ok(None)
    }
    fn has_stop_live(&self) -> bool {
        self.profile().caps.stop_transport
    }
    /// Stop clips, the transport and recording in Live at once; true when Live is stopped afterwards.
    async fn stop_live(&self, signal: Signal) -> Result<bool, RuntimeError> {
        let _ = signal;
        Ok(false)
    }
    /// The saved Set open in the DAW, by its file, once Kumi has read it: what a restart of the DAW opens again.
    fn open_set(&self) -> Option<String> {
        None
    }
    /// What the producer calls the DAW and a place in it (Live's integration: "Live", "Set"); plain words otherwise.
    fn words(&self) -> (&'static str, &'static str) {
        self.profile().word_pair()
    }
    /// Whether Kumi can open a saved place in the DAW ([`Integration::open_place`]); else the producer opens it.
    fn has_open_place(&self) -> bool {
        false
    }
    /// Open the saved place (a Set, a project) a kept conversation belongs to in the DAW, which may ask first whether to
    /// save the open one. `Err(why)` inside when it can't.
    async fn open_place(&self, place: &str, signal: Signal) -> Result<Result<(), String>, RuntimeError> {
        let _ = (place, signal);
        Ok(Err("Kumi can't open it from here.".into()))
    }
    fn has_show_message(&self) -> bool {
        self.profile().caps.status_line
    }
    /// A short line in the DAW's own window (Live's status bar), never a dialog, for a producer working there; true
    /// when it was shown. A DAW without such a place says false.
    async fn show_message(&self, text: &str, signal: Signal) -> Result<bool, RuntimeError> {
        let _ = (text, signal);
        Ok(false)
    }
    /// Whether the DAW is recording now; None when it can't say.
    async fn recording(&self, signal: Signal) -> Result<Option<bool>, RuntimeError> {
        let _ = signal;
        Ok(None)
    }
    /// Whether a play would record: the DAW records now, or its record is armed whatever the transport does (Live's
    /// Arrangement or Session Record, REAPER's record, Renoise's edit mode). None when it can't say, which a host that
    /// starts playback takes as yes.
    async fn record_armed(&self, signal: Signal) -> Result<Option<bool>, RuntimeError> {
        let _ = signal;
        Ok(None)
    }
    /// Whether this DAW can start a play `from` there; when it can't, why, in its words.
    fn plays_from(&self, from: &PlayFrom) -> Result<(), String> {
        let _ = from;
        Err(format!("Kumi doesn't start {}'s playback.", self.profile().words.app))
    }
    /// Starts the DAW's playback `from` there with its own transport, once `plays_from` said it can: nothing in the
    /// project changes but where play starts, and no change is kept in HISTORY.
    async fn play(&self, from: &PlayFrom, signal: Signal) -> Result<Played, RuntimeError> {
        let _ = (from, signal);
        Err(RuntimeError::plain(format!("Kumi doesn't start {}'s playback.", self.profile().words.app)))
    }
    /// Stops the DAW's playback with its own transport.
    async fn stop_playback(&self, signal: Signal) -> Result<Played, RuntimeError> {
        let _ = signal;
        Err(RuntimeError::plain(format!("Kumi doesn't stop {}'s playback.", self.profile().words.app)))
    }
    fn has_instant(&self) -> bool {
        self.profile().caps.instant
    }
    /// A fixed phrase's intent (core/phrases.rs) made as this DAW's change, with no model call: what changed, in
    /// words. None when it can't run as asked here (a track the Set doesn't have, or two that fit): the model takes it.
    async fn instant(&self, intent: &crate::core::phrases::Intent, signal: Signal) -> Result<Option<InstantOutcome>, RuntimeError> {
        let _ = (intent, signal);
        Ok(None)
    }
    fn has_device_tree(&self) -> bool {
        self.profile().caps.device_tree
    }
    /// A track's devices, racks' chains and what's in them, for FOCUS; None when Live can't say.
    async fn device_tree(&self, track_ref: &str, signal: Signal) -> Result<Option<DeviceTree>, RuntimeError> {
        let _ = (track_ref, signal);
        Ok(None)
    }
    fn has_clip_view(&self) -> bool {
        self.profile().caps.note_view
    }
    /// The MIDI clip in a Session slot, its notes and which are selected, for FOCUS; None for none (or audio).
    async fn clip_view(&self, slot_ref: &str, signal: Signal) -> Result<Option<ClipView>, RuntimeError> {
        let _ = (slot_ref, signal);
        Ok(None)
    }
    fn has_session_strip(&self) -> bool {
        self.profile().caps.launcher_grid
    }
    /// A track's Session slots around a scene, for FOCUS.
    async fn session_strip(&self, track_ref: &str, scene: f64, signal: Signal) -> Result<Option<SessionStrip>, RuntimeError> {
        let _ = (track_ref, scene, signal);
        Ok(None)
    }
    fn has_arrangement_strip(&self) -> bool {
        self.profile().caps.timeline_strip
    }
    /// The Arrangement at a glance (length, playhead, loop, locators), for FOCUS.
    async fn arrangement_strip(&self, signal: Signal) -> Result<Option<ArrangementStrip>, RuntimeError> {
        let _ = signal;
        Ok(None)
    }
    /// Whether the DAW can give FOCUS this kind of body: Live's views by their flags, unless the integration says.
    fn can_show(&self, kind: BodyKind) -> bool {
        match kind {
            BodyKind::Tree => self.has_device_tree(),
            BodyKind::Notes => self.has_clip_view(),
            BodyKind::Grid => self.has_session_strip(),
            BodyKind::Timeline => self.has_arrangement_strip(),
            _ => false,
        }
    }
    /// A pin as a recipe's blanks take it now: what was pinned where it is now, in the turn's short refs (a DAW whose refs
    /// are places moves them with its tracks); None when Kumi can't tell. Live's and REAPER's refs hold: as the pin was made.
    fn pin_for_recipe(&self, pin: &PinnedNode) -> Option<PinnedNode> {
        Some(pin.clone())
    }
    /// The focus as a model is shown it beside a look: its refs in the turn's short form, the one a look and a plan's
    /// steps use (Live's long refs become `track:7`, `clip_slot:3`), so FOCUS and the look number a track alike. A DAW
    /// whose refs are already the ones its steps take shows it as it is.
    fn model_focus(&self, focus: &DawFocus) -> DawFocus {
        focus.clone()
    }
    /// A ref as the look names it: Live's long ref (`E:track:6`) by the short name this turn's look gave it (`track:7`), so
    /// what the look showed of it is found by either. A ref the look never named, or a DAW whose refs are the ones its
    /// steps take, stays as it is.
    fn model_ref(&self, reference: &str) -> String {
        reference.to_string()
    }
    /// A body for FOCUS, read by the DAW; None when it can't say. Live's integration reads its views.
    async fn focus_body(&self, request: &BodyRequest, signal: Signal) -> Result<Option<FocusBody>, RuntimeError> {
        Ok(match request {
            BodyRequest::Tree { track_ref } => self.device_tree(track_ref, signal).await?.map(FocusBody::Tree),
            BodyRequest::Notes { item_ref } => self.clip_view(item_ref, signal).await?.map(FocusBody::Notes),
            BodyRequest::Grid { track_ref, index } => self.session_strip(track_ref, *index, signal).await?.map(FocusBody::Grid),
            BodyRequest::Timeline => self.arrangement_strip(signal).await?.map(FocusBody::Timeline),
            _ => None,
        })
    }
    fn has_audition(&self) -> bool {
        self.profile().caps.audition
    }
    /// Render candidates, hear them and set them against a reference (the audition tool's work); `Err(why)` inside says why not.
    async fn audition(&self, request: &AuditionRequest, signal: Signal) -> Result<Result<AuditionResult, String>, RuntimeError> {
        let _ = (request, signal);
        Err(absent())
    }
    fn has_goal(&self) -> bool {
        self.profile().caps.goal_rig
    }
    /// A goal's render rig over these candidates (kept open across generations), or why not.
    async fn goal(&self, request: &AuditionRequest, signal: Signal) -> Result<Result<Rc<dyn GoalRig>, String>, RuntimeError> {
        let _ = (request, signal);
        Err(absent())
    }
    /// The folder a host whose listening is restricted (`ListeningPolicy::Restricted`) gives the tool calls that follow
    /// for what they capture: its private per-call scratch, under the policy's root. None once the call ends. A pass
    /// under that policy captures nowhere else, and is refused without one. Ignored by default.
    fn listen_scratch(&self, _folder: Option<std::path::PathBuf>) {}
    /// The most a host whose listening is restricted lets the tool call that follows play in all, seconds, when its own
    /// deadline is shorter than the policy's limit (a form that hears the whole Arrangement): what can't play within it
    /// is refused before anything plays. None once the call ends. Ignored by default.
    fn listen_budget(&self, _seconds: Option<f64>) {}
    fn has_hear(&self) -> bool {
        self.profile().caps.hear
    }
    /// Read-only preflight for a bounded listen. Never installs, captures, creates scratch
    /// files or changes the DAW; the real hear call repeats the same preflight.
    async fn preview_hear(&self, request: &HearRequest, signal: Signal) -> Result<HearPreview, RuntimeError> {
        let _ = (request, signal);
        Err(absent())
    }
    /// Hear tracks (or the mix) in the Set directly: as they play now, or by playing a stretch of the Arrangement; a file each, or why not.
    async fn hear(&self, request: &HearRequest, signal: Signal) -> Result<Result<Vec<HeardTake>, String>, RuntimeError> {
        let _ = (request, signal);
        Err(absent())
    }
    /// Whether the DAW builds a device from a typed spec into its library ([`Integration::device_preview`],
    /// [`Integration::device_build`]): Live's Max for Live audio effects (CC-22).
    fn has_device_build(&self) -> bool {
        false
    }
    /// What building `spec` would write, reading only the library's folder for the free name: the device's name, its
    /// file, controls and code. `Err` inside carries the findings that refuse the spec; nothing is ever written.
    async fn device_preview(&self, spec: &serde_json::Value) -> Result<Result<DevicePreview, Vec<String>>, RuntimeError> {
        let _ = spec;
        Err(absent())
    }
    /// Builds `spec` as a new file in the library, never over one, as the preview named it (`file`), and waits for the
    /// DAW's browser to list it. `sha256` is the spec's approved hash, for the integration's own record: the caller (serve)
    /// checks it against the bytes it was given and has already refused a mismatch, so the integration doesn't check it.
    /// `Err` inside carries the findings that refuse it (a spec refused, or a free name that's no longer `file`); nothing
    /// is written then.
    async fn device_build(
        &self,
        spec: &serde_json::Value,
        sha256: &str,
        file: &str,
        signal: Signal,
    ) -> Result<Result<BuiltDevice, Vec<String>>, RuntimeError> {
        let _ = (spec, sha256, file, signal);
        Err(absent())
    }
    /// Whether the DAW places a verified plug-in preset in its library ([`Integration::preset_preview`],
    /// [`Integration::preset_place`]): Live's VST3 presets (CC-26).
    fn has_preset_place(&self) -> bool {
        false
    }
    /// What placing `bytes` as the preset `name` would write, reading only the library's folder: the file, the plug-in
    /// and its class. `Err` inside carries the findings that refuse it (bytes that aren't a preset of a catalogued
    /// plug-in, a name that can't be a file's, or a file of that name with other bytes); nothing is ever written.
    async fn preset_preview(&self, bytes: &[u8], name: &str) -> Result<Result<PresetPreview, Vec<String>>, RuntimeError> {
        let _ = (bytes, name);
        Err(absent())
    }
    /// Places `bytes` as the preview named them (`file`). First the DAW's browser must list the plug-in itself, in the
    /// format the preset loads (`not_installed`). Then it writes a new file, never over another (`changed` when `file`
    /// is no longer what these bytes would be written as), and waits for the browser to list it. The bytes are the
    /// caller's to have verified (serve checks the artifact's digest, writer and version); the integration checks only
    /// what it reads itself.
    async fn preset_place(
        &self,
        bytes: Vec<u8>,
        name: &str,
        file: &str,
        signal: Signal,
    ) -> Result<Result<PlacedPreset, PresetRefusal>, RuntimeError> {
        let _ = (bytes, name, file, signal);
        Err(absent())
    }
}

/// What building a device would write ([`Integration::device_preview`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevicePreview {
    pub name: String,
    /// The file it would be written as, from the library's root: "User Library/Kumi/Audio Effects/<free name>.amxd".
    pub file: String,
    /// Each control as the device has it: name, type, min, max, default, unit and options.
    pub controls: Vec<serde_json::Value>,
    pub code: String,
    pub lines: usize,
}

/// A device built into the DAW's library ([`Integration::device_build`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuiltDevice {
    pub name: String,
    /// The browser's item id, which loading the device takes.
    pub item: String,
    /// The file, labelled as in the preview.
    pub file: String,
    /// Where the file is on disk, for the caller to keep a copy of: never said to a model.
    pub path: std::path::PathBuf,
    /// Whether the DAW's browser listed it before the wait was over.
    pub listed: bool,
}

/// What placing a preset would write ([`Integration::preset_preview`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetPreview {
    /// The file's name without its extension, as the browser will list it.
    pub name: String,
    /// The file from the library's root: "User Library/Kumi/<Instruments|Audio Effects>/<name>.vstpreset".
    pub file: String,
    /// The plug-in's name as the built-in catalog has it.
    pub plugin: String,
    pub class_id: String,
    /// "instrument" or "effect", as the catalog has it.
    pub kind: String,
}

/// A preset placed in the DAW's library ([`Integration::preset_place`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedPreset {
    pub name: String,
    /// The browser's item id, which loading the preset takes; until `indexed`, the load waits for the browser to list it.
    pub item: String,
    /// The file, labelled as in the preview.
    pub file: String,
    /// Whether the DAW's browser listed it before the wait was over.
    pub indexed: bool,
    pub plugin: String,
    pub class_id: String,
}

/// Why a preset wasn't placed ([`Integration::preset_place`]); nothing was written.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetRefusal {
    /// `not_installed` (the browser doesn't list the plug-in in the format the preset loads), `changed` (the file the
    /// preview named is no longer these bytes' file) or `refused` (the bytes or the name).
    pub code: &'static str,
    pub reason: String,
}

/// A goal's candidate chain in Live: its track, what it is, and the knobs a search may move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalSlotInfo {
    pub name: String,
    pub label: String,
    pub chain: String,
    pub knobs: Vec<Knob>,
    /// Who each knob's device is (`Knob::device` to the device's identity: a built-in device's own name, a plug-in's
    /// format, maker and name as far as the DAW says them), for what Kumi remembers of the search. A device the rig
    /// doesn't name is known by its name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub devices: std::collections::BTreeMap<String, String>,
}

/// One trial of a generation: a slot's knobs set to these values.
#[derive(Debug, Clone, PartialEq)]
pub struct GenerationTrial {
    pub slot: String,
    pub knobs: Vec<Knob>,
    pub values: Vec<f64>,
    /// Hear it again, not from the cache.
    pub fresh: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GenerationOptions {
    pub screen: Option<bool>,
}

/// What a generation's render says of each trial.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Generation {
    pub scores: HashMap<String, f64>,
    pub gaps: HashMap<String, Vec<String>>,
    pub silent: Vec<String>,
    pub frozen: HashMap<String, HashSet<String>>,
    /// Each slot's gap no knob closes, when it has one.
    pub structural: HashMap<String, StructuralMove>,
    /// Rendered on the short window, and how many trials were heard from the cache.
    pub screened: bool,
    pub cached: usize,
}

/// A render rig a goal keeps open: its slots, a generation rendered and scored in one pass, the best kept, and closing.
#[async_trait(?Send)]
pub trait GoalRig {
    fn slots(&self) -> Vec<GoalSlotInfo>;
    /// The part is long enough to screen: early generations can render a short, characteristic window of it.
    fn screens(&self) -> bool;
    /// A candidate the model built mid-search joins (with a safety limiter at the end of its chain).
    async fn add(&self, candidate: &AuditionCandidate, signal: Signal) -> Result<Result<GoalSlotInfo, String>, RuntimeError>;
    /// Each trial's values set on its slot, all rendered in one silent pass, each scored against the reference.
    async fn generation(
        &self,
        trials: &[GenerationTrial],
        signal: Signal,
        options: Option<GenerationOptions>,
    ) -> Result<Generation, RuntimeError>;
    /// Prepare a final best to play on its own. Wait until the copy succeeds before
    /// tidying the candidates. Without this, a paused goal keeps its copy muted.
    fn will_tidy(&self) {}
    /// The best so far on a track of its own ("Kumi · Goal best"), replacing the last copy; its name, or why not.
    async fn keep_best(&self, slot: &str, knobs: &[Knob], values: &[f64], signal: Signal) -> Result<String, RuntimeError>;
    /// What the best just kept leaves out, when it holds only a part of its track: said beside where the best is.
    fn kept_only(&self) -> Option<String> {
        None
    }
    /// A slot left where it is at these values, its safety limiter's input back at 0 dB (a match's winner, tuned); why not, if it couldn't be.
    async fn settle(&self, slot: &str, knobs: &[Knob], values: &[f64], signal: Signal) -> Result<Option<String>, RuntimeError>;
    /// A finished goal's candidates: the top ones muted for the producer to A/B, the rest removed; what it did.
    async fn tidy(&self, top: &[String], signal: Signal) -> Result<Vec<String>, RuntimeError>;
    /// Close the listening pass and return any warnings.
    async fn close(&self) -> Result<Vec<String>, RuntimeError>;
    /// A leftover render track is a warning. A pass that might still be
    /// recording blocks all subsequent writes, even restoring earlier settings.
    async fn check_stopped(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
    async fn close_for_writes(&self, leftovers: &str) -> Result<Vec<String>, RuntimeError> {
        let notes = self.close().await.unwrap_or_else(|_| vec![leftovers.to_owned()]);
        self.check_stopped().await?;
        Ok(notes)
    }
    /// The goal's over: what its search left on the candidates' own tracks goes back, where a DAW's search moves them at all
    /// (REAPER's and Renoise's try copies); anything the producer should know. A settled winner keeps its values.
    async fn put_back(&self, _signal: Signal) -> Vec<String> {
        vec![]
    }
}

/// What kind of thing was pointed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PinKind {
    Device,
    /// Renoise's instruments: neither a track nor a device on one.
    Instrument,
    Chain,
    Track,
    Clip,
    Scene,
    ClipSlot,
    Selection,
}

/// A stretch of the Arrangement pointed at in Live, in beats from the Set's start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedTime {
    pub from_beat: f64,
    pub to_beat: f64,
}

/// What the producer pointed at, in Kumi (FOCUS's tree: a device or a chain) or in Live (its right-click
/// "Ask Kumi about this": a track, a clip, a scene, a slot, a device, or a stretch of the Arrangement):
/// "this" in their next messages. Names are data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedNode {
    /// The track it's on; empty for a scene.
    pub track_ref: String,
    pub r#ref: String,
    pub node: PinKind,
    pub name: String,
    /// Its racks and chains, outermost first.
    pub trail: Vec<String>,
    /// Its neighbours in the same chain, or on the track.
    pub siblings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    /// Pointed at in Live (right-click), not in Kumi's FOCUS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
    /// A stretch of the Arrangement pointed at in Live, in beats from the Set's start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<PinnedTime>,
    /// The layout its refs were read at, where refs are places (Renoise's): it's carried from there to where it is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<u64>,
}

/// What the producer named with `@` in a message: one exact thing, so the model never guesses which they mean. Unlike
/// the pin, which stays "this" until it's let go, a reference belongs to the message it's in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum Reference {
    /// Something in the project, named as a pin names it: its refs carry it to the DAW, which checks it.
    Daw { node: PinnedNode },
    /// A sound in the producer's library, by its path in the library's index.
    Sample { path: String, name: String },
    /// One of the producer's palettes.
    Palette { id: String, name: String },
    /// A technique Kumi remembers.
    Technique { id: String, name: String },
}

/// `(state: ConnectionState, cause?: DisconnectCause) => void`.
pub type ConnectionListener = Rc<dyn Fn(ConnectionState, Option<DisconnectCause>)>;
pub type IntegrationFactory = Box<dyn Fn(ConnectionListener) -> Rc<dyn Integration>>;

/// What changed in a saved Set while Kumi wasn't running, in plain words. Names are data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatchUp {
    pub set: String,
    /// When Kumi last saw the Set, in ms since the epoch.
    pub last_seen_at: i64,
    pub lines: Vec<String>,
    /// Changes not listed.
    pub more: usize,
    /// Live went away and came back while Kumi was running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_reconnect: Option<bool>,
}

/// A lesson Kumi learned from a match run (or forgot).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LessonAction {
    Learned,
    Updated,
    Forgot,
}

/// Something Kumi did in Live that isn't a change to the Set: playing, launching, recording, showing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionEvent {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<bool>,
}

/// What the producer picked with a key among the options Kumi offered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum Picked {
    /// One of the options Kumi's answer ended on: the question, the options, and the one picked (from 0).
    Answer { question: String, options: Vec<String>, index: usize },
    /// Whether to keep the technique Kumi offered after an answer.
    Technique { name: String, keep: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum SessionEvent {
    Focus {
        focus: Option<LiveFocus>,
    },
    /// The producer pointed at something in Live (right-click "Ask Kumi about this"): the app pins it.
    Pointed {
        pin: PinnedNode,
    },
    Change {
        change: ChangeRecord,
    },
    CatchUp {
        catch_up: CatchUp,
    },
    /// A kept conversation continues (`lines` are its recent exchanges): the Set's own, one chosen in
    /// /conversations (`chosen`), or one this model couldn't continue (`unreadable`, shown only).
    /// `changes` are its HISTORY, which Kumi can't undo any more. `replay` is what its log holds of its last requests,
    /// to show them again as they happened; without one (kept before there were logs), the screen shows `lines`.
    Resumed {
        saved_at: i64,
        lines: Vec<TranscriptLine>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        changes: Option<Vec<ChangeRecord>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chosen: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unreadable: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replay: Option<crate::core::session_log::Replay>,
    },
    /// The conversation the producer chose belongs to another Set: open it there, carry on here in a copy, or leave it.
    /// `ask` None: the question is no longer open.
    SetAsked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ask: Option<SetAsk>,
    },
    /// A request that didn't go: Live stopped it and is back, or it was too long to send. The app puts `text` back, to
    /// send again or in part.
    Resend {
        text: String,
    },
    State {
        state: TurnState,
    },
    Connection {
        state: ConnectionState,
    },
    Observation {
        label: String,
        /// The project's name, as the DAW gives it (the label says it in words).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Notice {
        message: String,
    },
    /// `kind` and `provider` say what failed and where, so an app can offer the fix (sign in, choose a model).
    Error {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<FailureKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
    },
    TurnComplete {
        result: TurnResult,
        elapsed_ms: u64,
    },
    /// A lesson Kumi learned from a match run (or forgot): its line, as /memory shows it.
    Lesson {
        action: LessonAction,
        id: String,
        line: String,
    },
    Match(MatchStatus),
    Goal(GoalStatus),
    /// A /goal objective's status: where it is, turns and time against its budget, and the last check.
    Objective(crate::core::goal_mode::ObjectiveStatus),
    /// No goal to show: there's none here, or another Set is open.
    ObjectiveCleared,
    Heard(HeardEvent),
    Auditioned(AuditionEvent),
    /// A round of a judged run: its target, change, numbers before and after, keep or revert, and what's next.
    Judged(kumi_listening::round::Round),
    /// Where the loop is: rounds, kept and taken back, listens, time, the next target.
    Loop(crate::core::loop_run::LoopStatus),
    Watched(WatchedEvent),
    Web(WebEvent),
    Library(LibraryEvent),
    /// How learning the producer's own music is going.
    Music(MusicEvent),
    Recipe(RecipeEvent),
    Technique(TechniqueEvent),
    /// What a tool at work is doing now ("looking at 2:05"), for NOW; it ends with the tool.
    Doing {
        text: String,
    },
    /// Something Kumi did in Live that isn't a change to the Set: playing, launching, recording, showing.
    Action(ActionEvent),
    /// Live's transport as it is now (None: not known, Live gone), for the beat light.
    Transport {
        transport: Option<LiveTransport>,
    },
    /// Kumi started or stopped watching the producer work in Live (watch_me).
    Watching {
        on: bool,
    },
    /// A background job started, moved on or ended: its whole status, by its id.
    Job(crate::core::jobs::JobStatus),
    /// Kumi carries on by itself with a job's result, as the request it was started for asked: an answer follows.
    CarryOn {
        job: u32,
        title: String,
    },
    /// The session's palette as it is now, after a change (None: it has none).
    Palette {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        palette: Option<crate::core::palette::PaletteView>,
    },
    /// The producer took requests back: `requests` is how many (the conversation's last ones), and `replay` the
    /// conversation as it now stands, to show again as a conversation taken up shows its log (None: nothing of it is
    /// left to show). The log has its own line for it.
    TakenBack {
        requests: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replay: Option<crate::core::session_log::Replay>,
    },
    /// The producer carried on in a copy of the conversation from before one of its requests: `from` is the original,
    /// which stays as it is, and `replay` the copy as it stands, to show as a conversation taken up shows its log (None:
    /// nothing of it to show). Nothing in the DAW changed. The copy's log begins as its own copy, so this isn't logged.
    Forked {
        from: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replay: Option<crate::core::session_log::Replay>,
    },
    /// Words of a side question's answer as they're written (the protocol's `aside` request with this `id`).
    Aside {
        id: u32,
        text: String,
    },
    /// What a /slots fetch or check under way says (the protocol's `slots` request with this `id`).
    SlotsProgress {
        id: u32,
        line: String,
    },
    /// How a ChatGPT sign-in under way goes (the protocol's `sign-in-chatgpt` request with this `id`): the address the
    /// browser is to open, or the code to type.
    SignIn {
        id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<kumi_ai::auth::openai_codex::DevicePrompt>,
    },
    #[serde(untagged)]
    Kernel(KernelEvent),
    #[serde(untagged)]
    Memory(MemoryEvent),
}

/// A tool's event, as the session's own.
impl From<ToolEvent> for SessionEvent {
    fn from(event: ToolEvent) -> Self {
        match event {
            ToolEvent::Doing { text } => SessionEvent::Doing { text },
            ToolEvent::Notice { message } => SessionEvent::Notice { message },
            ToolEvent::Heard(heard) => SessionEvent::Heard(heard),
            ToolEvent::Watched(watched) => SessionEvent::Watched(watched),
            ToolEvent::Web(web) => SessionEvent::Web(web),
        }
    }
}

/// Where a tool's events go: on to `emit`, as the session's own.
pub fn tool_events(emit: &Rc<dyn Fn(SessionEvent)>) -> Rc<dyn Fn(ToolEvent)> {
    let emit = emit.clone();
    Rc::new(move |event| emit(event.into()))
}

impl SessionEvent {
    /// What the app is told of an observation: its label, and the project's name as the DAW gives it.
    pub fn observed(observation: &Observation) -> SessionEvent {
        SessionEvent::Observation {
            label: observation.label.clone(),
            name: observation.identity.as_ref().map(|identity| identity.name.clone()),
        }
    }
}

impl From<KernelEvent> for SessionEvent {
    fn from(event: KernelEvent) -> Self {
        Self::Kernel(event)
    }
}

impl From<MemoryEvent> for SessionEvent {
    fn from(event: MemoryEvent) -> Self {
        Self::Memory(event)
    }
}

impl From<MatchStatus> for SessionEvent {
    fn from(status: MatchStatus) -> Self {
        Self::Match(status)
    }
}

impl From<GoalStatus> for SessionEvent {
    fn from(status: GoalStatus) -> Self {
        Self::Goal(status)
    }
}

impl From<AuditionEvent> for SessionEvent {
    fn from(event: AuditionEvent) -> Self {
        Self::Auditioned(event)
    }
}

/// "producer": true of them in any project; "set": about one saved Set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryScope {
    Producer,
    Set,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryNote {
    /// "p3" (about the producer) or "s3" (about the Set): what the model and /memory name it by.
    pub id: String,
    pub text: String,
    /// Epoch milliseconds it was written.
    pub at: i64,
    /// The producer pinned it: a full store never drops it to make room.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

/// What the producer changes about a note in /memory, without the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteChange {
    Text(String),
    Pinned(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Memory {
    pub producer: Vec<MemoryNote>,
    pub set: Vec<MemoryNote>,
}

/// How keeping a note went: kept (with the note it replaced, or that made room), or not, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Remembering {
    Kept {
        note: MemoryNote,
        replaced: Option<MemoryNote>,
    },
    /// `replaces` names no note in the scope.
    NoSuchNote,
    /// The scope is full and every note in it is pinned.
    AllPinned,
}

#[async_trait(?Send)]
pub trait MemoryStore {
    /// Notes about the producer, and about the saved Set `project` when there is one.
    async fn load(&self, project: Option<&str>) -> Result<Memory, RuntimeError>;
    async fn save(&self, scope: MemoryScope, project: Option<&str>, notes: &[MemoryNote]) -> Result<(), RuntimeError>;
    /// Keep a note: in place of `replaces` (keeping its pin), or added with the next id, the oldest
    /// unpinned making room when the scope is full.
    async fn remember(
        &self,
        scope: MemoryScope,
        project: Option<&str>,
        text: &str,
        replaces: Option<&str>,
        at: i64,
    ) -> Result<Remembering, RuntimeError> {
        let memory = self.load(project).await?;
        let mut notes = if scope == MemoryScope::Set { memory.set } else { memory.producer };
        let remembering = crate::core::memory::remember_in(&mut notes, scope, text, replaces, at);
        if matches!(remembering, Remembering::Kept { .. }) {
            self.save(scope, project, &notes).await?;
        }
        Ok(remembering)
    }
    /// The producer's change to a note (its words already checked): the note as changed, if there is one.
    async fn change(
        &self,
        scope: MemoryScope,
        project: Option<&str>,
        id: &str,
        change: NoteChange,
        at: i64,
    ) -> Result<Option<MemoryNote>, RuntimeError> {
        let memory = self.load(project).await?;
        let mut notes = if scope == MemoryScope::Set { memory.set } else { memory.producer };
        let Some(note) = notes.iter_mut().find(|n| n.id == id) else {
            return Ok(None);
        };
        match change {
            NoteChange::Text(text) => {
                note.text = text;
                note.at = at;
            }
            NoteChange::Pinned(pinned) => note.pinned = pinned,
        }
        let note = note.clone();
        self.save(scope, project, &notes).await?;
        Ok(Some(note))
    }
    /// Append as many unsaved notes as fit and return the length of the committed prefix.
    async fn add(&self, scope: MemoryScope, project: Option<&str>, texts: &[String], at: i64) -> Result<usize, RuntimeError> {
        let memory = self.load(project).await?;
        let mut notes = if scope == MemoryScope::Set { memory.set } else { memory.producer };
        let count = crate::core::memory::add_in(&mut notes, scope, texts, at).len();
        if count > 0 {
            self.save(scope, project, &notes).await?;
        }
        Ok(count)
    }
    /// Forget a note the producer no longer wants: the note, if there was one.
    async fn forget(&self, scope: MemoryScope, project: Option<&str>, id: &str) -> Result<Option<MemoryNote>, RuntimeError> {
        let memory = self.load(project).await?;
        let mut notes = if scope == MemoryScope::Set { memory.set } else { memory.producer };
        let Some(index) = notes.iter().position(|n| n.id == id) else {
            return Ok(None);
        };
        let note = notes.remove(index);
        self.save(scope, project, &notes).await?;
        Ok(Some(note))
    }
}

/// How learning the library is going, for the app to show (a `{ type: "library" }` session event).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryEvent {
    pub status: LibraryStatus,
}

/// How learning the producer's own music is going, for the app to show (a `{ type: "music" }` session event).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MusicEvent {
    pub status: kumi_listening::music::learning::MusicStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecipeAction {
    Saved,
    Updated,
    Running,
    Forgotten,
}

/// A recipe saved, run or removed, for the app to show (a `{ type: "recipe" }` session event).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeEvent {
    pub action: RecipeAction,
    pub name: String,
    pub steps: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TechniqueAction {
    Offered,
    Kept,
    Updated,
    Used,
    Forgot,
}

/// A technique offered for keeping after an answer (its id empty, or that of the technique it would refine),
/// kept on the producer's yes, updated, read for use, or forgotten. Names are data (a `{ type: "technique" }`
/// session event).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TechniqueEvent {
    pub action: TechniqueAction,
    pub technique: TechniqueSummary,
}

/// A technique as the app lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TechniqueSummary {
    pub id: String,
    pub name: String,
    pub fits: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// A recipe's blank: its name and what it's for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeParam {
    pub name: String,
    pub about: String,
}

/// A recipe as the app lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeSummary {
    pub name: String,
    pub about: String,
    pub params: Vec<RecipeParam>,
    pub steps: usize,
    pub used: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<f64>,
    pub created: f64,
}

/// A note written or removed, for the app to show; `pending` while the Set isn't saved yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MemoryEvent {
    Remembered {
        scope: MemoryScope,
        note: MemoryNote,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replaced: Option<MemoryNote>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending: Option<bool>,
    },
    Forgot {
        scope: MemoryScope,
        note: MemoryNote,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatus {
    pub state: TurnState,
    pub connection: ConnectionState,
    pub turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<String>,
}

/// What the integration reports outside a turn's own events: a change Kumi made (kept with the
/// conversation, for HISTORY), an action in Live, or an audition.
#[derive(Debug, Clone, PartialEq)]
pub enum WatchEvent {
    Change(ChangeRecord),
    Action(ActionEvent),
    Audition(AuditionEvent),
    Judged(kumi_listening::round::Round),
}

/// What Kumi remembers now: about the producer, and about the open Set when it's saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryView {
    /// Absent on older hosts. The visible reference includes the revision to protect stale edits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<DecisionView>,
    /// Titles of project reports, stored separately from short notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub studies: Vec<MemoryNote>,
    #[serde(flatten)]
    pub memory: Memory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_name: Option<String>,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionView {
    pub key: String,
    pub topic: String,
    pub detail: String,
    pub edit: String,
    pub stopped: bool,
    pub global: bool,
}

/// Something Kumi learned, as one line with an id to forget it by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptLine {
    pub id: String,
    pub line: String,
}

/// A lesson from matching sounds: its line, and when it was learned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LessonEntry {
    pub id: String,
    pub line: String,
    pub at: f64,
}

/// A file the producer added to a request, pasted or dragged in: a picture the model sees, or any
/// file, which the model works with by its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub path: String,
    pub name: String,
    pub media_type: String,
    pub bytes: u64,
}

/// A picture the model sees with the producer's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub name: String,
    pub media_type: String,
    pub data: Vec<u8>,
}

/// What running a recipe did, in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeOutcome {
    pub text: String,
    pub is_error: bool,
}

/// One of the producer's requests in the conversation, for taking it back: when it was asked (which names it), their
/// words, and the changes Kumi made answering it, each as HISTORY holds it now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Requested {
    pub at: i64,
    pub words: String,
    pub changes: Vec<ChangeRecord>,
}

/// What taking requests back did: how many of the conversation's requests went (the last ones), the words of the
/// earliest of them to edit and send again, the changes undone, and the one whose undo failed, which stopped it there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TakenBack {
    pub requests: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    pub undone: Vec<ChangeRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<ChangeRecord>,
}

/// A fixed phrase run with no model call ("tempo 124"): what changed, in words, as Kumi says it.
#[derive(Debug, Clone, PartialEq)]
pub struct InstantOutcome {
    pub text: String,
    pub is_error: bool,
}

/// Where a play starts, as the producer asked: where the DAW is; a timeline's bar (from 1) or beat (quarter notes from
/// the start); a tracker's sequence slot (from 1) and line (from 0); Live's Session clip (its ref) or scene (from 0).
#[derive(Debug, Clone, PartialEq)]
pub enum PlayFrom {
    Here,
    Bar(u32),
    Beat(f64),
    Slot { slot: Option<u32>, line: Option<u32> },
    Clip(String),
    Scene(u32),
}

/// Where a play or a stop left the DAW: playing or not, and where (quarter notes from the start) when it said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Played {
    pub playing: bool,
    pub position_beats: Option<f64>,
}

/// What /music shows: what Kumi knows of the producer's music and how learning it goes, whether they agreed it learns
/// it, whether they paused it, and (before they add a folder) the usual place Kumi found songs in.
#[derive(Debug, Clone, PartialEq)]
pub struct MusicView {
    pub status: kumi_listening::music::learning::MusicStatus,
    pub agreed: bool,
    pub held: bool,
    pub found: Option<kumi_listening::music::folders::Found>,
}
