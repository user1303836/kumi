//! A session on a thread of its own, behind [`SessionHandle`]: the front end's thread draws and reads keys while the
//! session works (a model's answer, the DAW's reads, a learn). The session is built on its thread and lives there, `Rc`s
//! and all. What crosses is the protocol's: requests go down; back up, in the order they happened, come the session's
//! events, what its reads say now ([`Snapshot`]), each request's reply, and a panic. The front end's side hands a reply to
//! whoever waits for it only once every event sent before it was handled, and the reads are sent before what changed
//! them, so a front end sees what it would have with the session in its own thread ([`InProcess`](crate::core::protocol::InProcess)).

use crate::core::{
    contracts::*,
    jobs::{JobDetail, JobStatus},
    protocol::{op, Capabilities, ModelsView, Op, Reply, SessionHandle},
    view::BodyKind,
};
use async_trait::async_trait;
use futures::future::{FutureExt, LocalBoxFuture, Shared};
use kumi_ai::providers::ProviderId;
use kumi_types::{contracts::LibraryStatus, errors::RuntimeError};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, Notify};

/// What builds the session on its thread, given where its events go: its stores, its factories, the session itself.
pub type Build = Box<dyn FnOnce(Rc<dyn Fn(SessionEvent)>) -> LocalBoxFuture<'static, Result<Built, RuntimeError>> + Send>;

/// The session built on its thread, reached through its handle there (`InProcess` for Kumi's own, a test's handle in a
/// test), and what the thread does as it ends, once the front end has let go and before what's still under way is
/// given its grace (the background learning closed, say).
pub struct Built {
    pub session: Rc<dyn SessionHandle>,
    pub ending: Option<LocalBoxFuture<'static, ()>>,
}

impl Built {
    pub fn new(session: Rc<dyn SessionHandle>) -> Built {
        Built { session, ending: None }
    }
}

/// How long what's still under way as the session's thread ends is given (a save, the log's last lines): as long as
/// the front end's thread gives its own (`kumi`'s shutdown).
const GRACE: Duration = Duration::from_secs(2);
/// How long what the session does as it ends may take: the library's and the music's learners get 1.5 s each to stop.
const ENDING: Duration = Duration::from_millis(3_500);

/// Every kind of body FOCUS shows, for which of them the session can show.
const SHOWN: [BodyKind; 9] = [
    BodyKind::Tree,
    BodyKind::Notes,
    BodyKind::Grid,
    BodyKind::Timeline,
    BodyKind::Tracker,
    BodyKind::Matrix,
    BodyKind::Keyzones,
    BodyKind::Routing,
    BodyKind::Mixer,
];
// A kind added later goes in SHOWN too: this match stops compiling without it.
fn _shown(kind: BodyKind) {
    match kind {
        BodyKind::Tree
        | BodyKind::Notes
        | BodyKind::Grid
        | BodyKind::Timeline
        | BodyKind::Tracker
        | BodyKind::Matrix
        | BodyKind::Keyzones
        | BodyKind::Routing
        | BodyKind::Mixer => {}
    }
}

/// What the session's reads say now. The front end's side answers them from this, sent whenever it changed and before
/// the event or reply that comes with it. Only what's cheap to read: a job's details come for the one watched alone.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub status: SessionStatus,
    pub answering_fallback: Option<String>,
    pub library: Option<LibraryStatus>,
    pub open_set: Option<String>,
    pub jobs: Vec<JobStatus>,
    pub can_background: bool,
    pub shows: Vec<BodyKind>,
    pub models: Option<ModelsView>,
    /// The context windows of the model chosen and of the fallback, the two that answer.
    pub windows: Vec<(String, f64)>,
}

impl Snapshot {
    fn read(handle: &dyn SessionHandle) -> Snapshot {
        let models = handle.models();
        let answering = models.iter().flat_map(|view| [view.current.model.clone(), view.fallback.clone()]).flatten();
        let windows = answering.filter_map(|model| Some((model.clone(), handle.context_window(&model)?))).collect();
        Snapshot {
            status: handle.status(),
            answering_fallback: handle.answering_fallback(),
            library: handle.library(),
            open_set: handle.open_set(),
            jobs: handle.jobs(),
            can_background: handle.can_background(),
            shows: SHOWN.into_iter().filter(|kind| handle.can_show(*kind)).collect(),
            models,
            windows,
        }
    }
}

/// What goes down to the session's thread.
enum Down {
    /// A native front end asks for the session to close before its thread finishes.
    Shutdown,
    Op {
        id: u64,
        op: Op,
    },
    /// The job whose details the front end shows (None: none now).
    Watch {
        job: Option<u32>,
        _permit: Option<tokio::sync::OwnedSemaphorePermit>,
    },
}

/// What comes back up, in the order it happened.
pub enum Back {
    /// First, once the session is built: what it can do, and what its reads say.
    Hello {
        capabilities: Capabilities,
        snapshot: Snapshot,
    },
    Event(SessionEvent),
    Snapshot(Snapshot),
    /// The details of the job watched, when they changed.
    Job(Option<(u32, JobDetail)>),
    Reply {
        id: u64,
        reply: Result<Reply, RuntimeError>,
    },
    /// The session's thread panicked, or the session couldn't be built: what it said. Nothing comes after it.
    Fatal(String),
    /// Last, as the thread ends once the front end let it: whether everything under way finished within its grace.
    Ended {
        drained: bool,
    },
}

/// The terminal drains its own channel. A native host might stop consuming updates while
/// the session is still working. Never block the worker (which must be able to cancel), or
/// let the window continue on silently missing events. Reserve one final slot to report it.
#[derive(Clone)]
enum Output {
    Terminal(mpsc::UnboundedSender<Back>),
    Native { updates: mpsc::Sender<Back>, commands: mpsc::WeakUnboundedSender<Down>, failure: Arc<OnceLock<String>> },
}
impl Output {
    fn send(&self, update: Back) {
        match self {
            Self::Terminal(tx) => {
                let _ = tx.send(update);
            }
            Self::Native { updates, commands, failure } => {
                // All sends come from the worker. Tokio catches a panic inside a task, so
                // initiate shutdown here even if the host has stopped reading altogether.
                if failure.get().is_some() {
                    return;
                }
                let why = match update {
                    Back::Fatal(why) => why,
                    _ if updates.capacity() <= 1 => "The desktop stopped reading Kumi's updates. The session closed.".into(),
                    _ => {
                        let _ = updates.try_send(update);
                        return;
                    }
                };
                let _ = failure.set(why);
                if let Some(tx) = commands.upgrade() {
                    let _ = tx.send(Down::Shutdown);
                }
            }
        }
    }

    /// Only the worker's last message is sent after the process resources are available for reuse.
    fn finish(&self, end: Back) {
        match self {
            Self::Terminal(_) => self.send(end),
            Self::Native { updates, failure, .. } => {
                let last = failure.get().map(|why| Back::Fatal(why.clone())).unwrap_or(end);
                let _ = updates.try_send(last);
            }
        }
    }
}

thread_local! {
    /// On the session's thread: where a panic there goes.
    static PANICS: RefCell<Option<Output>> = const { RefCell::new(None) };
}

/// Once in a process, before its first session's thread: a panic on a session's thread goes to its front end as the
/// session's end, whichever front end it has (tokio would catch one in a request's task, and nothing would answer it).
/// The screen's own hook asks the same first; any other panic goes on to the hook there was.
fn hook_panics() {
    static HOOKED: std::sync::Once = std::sync::Once::new();
    HOOKED.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !session_panicked(info) {
                previous(info);
            }
        }));
    });
}

/// Whether a panic is the session's own, on its thread. Then it's sent to the front end, which ends in order (the
/// terminal given back, then the message), and the front end's hook leaves the terminal alone: false elsewhere.
pub fn session_panicked(info: &std::panic::PanicHookInfo) -> bool {
    PANICS.with(|panics| {
        let Ok(panics) = panics.try_borrow() else { return false };
        let Some(back) = panics.as_ref() else { return false };
        let said =
            info.payload().downcast_ref::<&str>().map(|said| said.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned());
        let at = info.location().map(|at| format!(" ({}:{})", at.file(), at.line())).unwrap_or_default();
        back.send(Back::Fatal(format!("{}{at}", said.as_deref().unwrap_or("it stopped"))));
        true
    })
}

/// The session's side: what it sends back, and what its reads said last.
struct Core {
    back: Output,
    /// The session's handle in this thread, once built (what comes before goes once it's ready).
    serving: RefCell<Option<Rc<dyn SessionHandle>>>,
    early: RefCell<Vec<SessionEvent>>,
    last: RefCell<Option<Snapshot>>,
    watched: Cell<Option<u32>>,
    last_job: RefCell<Option<(u32, JobDetail)>>,
    /// The job's details are read again once, after what's under way now.
    job_due: Cell<bool>,
}

impl Core {
    /// The reads, sent first when they changed.
    fn reads_changed(&self) {
        let Some(handle) = self.serving.borrow().clone() else { return };
        let now = Snapshot::read(&*handle);
        if self.last.borrow().as_ref() != Some(&now) {
            *self.last.borrow_mut() = Some(now.clone());
            self.back.send(Back::Snapshot(now));
        }
    }
    fn event(self: &Rc<Self>, event: SessionEvent) {
        if self.serving.borrow().is_none() {
            self.early.borrow_mut().push(event);
            return;
        }
        self.reads_changed();
        self.back.send(Back::Event(event));
        self.job_soon();
    }
    fn reply(self: &Rc<Self>, id: u64, reply: Result<Reply, RuntimeError>) {
        self.reads_changed();
        self.back.send(Back::Reply { id, reply });
        self.job_soon();
    }
    /// The watched job's details, read once after the events and replies under way (a step's output streams by
    /// pieces), and sent when they changed.
    fn job_soon(self: &Rc<Self>) {
        if self.watched.get().is_none() || self.job_due.replace(true) {
            return;
        }
        let core = self.clone();
        tokio::task::spawn_local(async move {
            tokio::task::yield_now().await;
            core.job_due.set(false);
            core.job_now();
        });
    }
    fn job_now(&self) {
        let Some(handle) = self.serving.borrow().clone() else { return };
        let now = self.watched.get().and_then(|id| Some((id, handle.job(id)?)));
        if *self.last_job.borrow() != now {
            *self.last_job.borrow_mut() = now.clone();
            self.back.send(Back::Job(now));
        }
    }
}

/// The session's thread: its own runtime, the session built, then its requests served until the handle goes.
fn session_thread(build: Build, down: mpsc::UnboundedReceiver<Down>, back: Output, guard: impl Send) {
    PANICS.with(|panics| *panics.borrow_mut() = Some(back.clone()));
    let _let_go = LetGo;
    let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serve(build, down, back.clone())));
    drop(guard);
    back.finish(end.unwrap_or_else(|_| Back::Fatal("Kumi's session stopped unexpectedly".into())));
}

/// Lets go of where a panic went while the thread is whole, as `serve` returns or a panic unwinds it: the last sender's
/// drop closes its channel, which wakes the screen's side through tokio's own thread-locals, and those are gone once
/// the thread ends.
struct LetGo;

impl Drop for LetGo {
    fn drop(&mut self) {
        PANICS.with(|panics| panics.borrow_mut().take());
    }
}

fn serve(build: Build, mut down: mpsc::UnboundedReceiver<Down>, back: Output) -> Back {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => return Back::Fatal(format!("its thread couldn't start: {error}")),
    };
    let local = tokio::task::LocalSet::new();
    let finished = local.block_on(&runtime, async move {
        let core = Rc::new(Core {
            back: back.clone(),
            serving: RefCell::new(None),
            early: RefCell::new(vec![]),
            last: RefCell::new(None),
            watched: Cell::new(None),
            last_job: RefCell::new(None),
            job_due: Cell::new(false),
        });
        let emit: Rc<dyn Fn(SessionEvent)> = {
            let core = core.clone();
            Rc::new(move |event| core.event(event))
        };
        let Built { session: handle, ending } = build(emit.clone()).await?;
        // What the handle says of its own (an aside's words, a sign-in's code) goes back as the session's events do.
        handle.listen(emit);
        let snapshot = Snapshot::read(&*handle);
        *core.last.borrow_mut() = Some(snapshot.clone());
        back.send(Back::Hello { capabilities: handle.capabilities(), snapshot });
        *core.serving.borrow_mut() = Some(handle.clone());
        for event in std::mem::take(&mut *core.early.borrow_mut()) {
            core.event(event);
        }
        // Each request served on its own, in the order they came, as the front end's thread served them.
        let mut closed = true;
        while let Some(down) = down.recv().await {
            match down {
                Down::Shutdown => {
                    let close = handle.send(op::Close {}.into());
                    closed = matches!(tokio::time::timeout(Duration::from_secs(6), close).await, Ok(Ok(_)));
                    core.reads_changed();
                    break;
                }
                Down::Op { id, op } => {
                    let (handle, core) = (handle.clone(), core.clone());
                    tokio::task::spawn_local(async move {
                        let reply = handle.send(op).await;
                        core.reply(id, reply);
                    });
                }
                Down::Watch { job, .. } => {
                    core.watched.set(job);
                    core.job_now();
                }
            }
        }
        // The front end has let go: what the session does as it ends, while it's whole (and never longer than it may).
        let finished = match ending {
            Some(ending) => tokio::time::timeout(ENDING, ending).await.is_ok(),
            None => true,
        };
        // Then the session goes (it holds where its events go, which holds this side: let go of it here, or neither
        // would ever drop).
        core.serving.borrow_mut().take();
        Ok::<_, RuntimeError>(closed && finished)
    });
    // What's still under way (a save, the log's last lines) is given its grace, as the front end's thread gives its own;
    // then the thread ends, and says whether everything finished in it.
    let began = Instant::now();
    let drained = runtime.block_on(async { tokio::time::timeout(GRACE, local).await.is_ok() });
    runtime.shutdown_timeout(GRACE.saturating_sub(began.elapsed()));
    match finished {
        Ok(finished) => Back::Ended { drained: finished && drained },
        Err(error) => Back::Fatal(error.message()),
    }
}

/// The front end's side of a session on its own thread.
pub struct Threaded {
    /// Where requests go, until the front end lets the thread end.
    down: RefCell<Option<mpsc::UnboundedSender<Down>>>,
    capabilities: Capabilities,
    reads: RefCell<Snapshot>,
    job: RefCell<Option<(u32, JobDetail)>>,
    watched: Cell<Option<u32>>,
    waiting: RefCell<HashMap<u64, oneshot::Sender<Result<Reply, RuntimeError>>>>,
    next: Cell<u64>,
    on_event: RefCell<Option<Rc<dyn Fn(SessionEvent)>>>,
    /// The session's events that came before anything listened, handed over in order once something does.
    unheard: RefCell<Vec<SessionEvent>>,
    /// Something listens now: what came before it is handed over.
    heard: Rc<Notify>,
    on_fatal: RefCell<Option<Rc<dyn Fn(String)>>>,
    /// Why the session ended, once it did on its own (a panic, its thread gone).
    ended: RefCell<Option<String>>,
    /// The front end let the thread end ([`Threaded::close_thread`]): its end is no surprise.
    closing: Cell<bool>,
    /// Everyone waiting for shutdown sees the same result, even if the first caller stops waiting.
    thread_end: Shared<oneshot::Receiver<bool>>,
}

impl Threaded {
    /// The session `build` makes, on a thread of its own, once it's ready. Why not, when it couldn't be built, or its
    /// thread panicked or ended first.
    pub async fn spawn(build: Build) -> Result<Rc<Threaded>, RuntimeError> {
        Threaded::start(build)?.ready().await
    }
    /// The thread that builds the session, started now: the front end's thread does what doesn't need the session
    /// meanwhile, then waits for it with [`Starting::ready`].
    pub fn start(build: Build) -> Result<Starting, RuntimeError> {
        let (down, down_rx) = mpsc::unbounded_channel();
        let (back_tx, back) = mpsc::unbounded_channel();
        Self::launch(build, down_rx, Output::Terminal(back_tx), ())?;
        Ok(Starting { down, back })
    }
    fn launch(
        build: Build,
        down_rx: mpsc::UnboundedReceiver<Down>,
        back_tx: Output,
        guard: impl Send + 'static,
    ) -> Result<(), RuntimeError> {
        hook_panics();
        std::thread::Builder::new()
            .name("kumi-session".into())
            .spawn(move || session_thread(build, down_rx, back_tx, guard))
            .map_err(|error| RuntimeError::plain(format!("its thread couldn't start: {error}")))?;
        Ok(())
    }
}

/// A session's thread, started and building it ([`Threaded::start`]).
pub struct Starting {
    down: mpsc::UnboundedSender<Down>,
    back: mpsc::UnboundedReceiver<Back>,
}

/// A native event loop's handle. No Tokio runtime or LocalSet required on the caller's thread.
/// Keep receiving updates while a request runs. Commands are independent so Cancel can interrupt Submit.
/// Only an in-process, trusted front end should have this handle (requests include access to files and sign-in).
pub struct NativeSession {
    down: Option<mpsc::UnboundedSender<Down>>,
    back: Option<mpsc::Receiver<Back>>,
    watches: Arc<tokio::sync::Semaphore>,
    next: u64,
    pending: usize,
}

impl NativeSession {
    /// Start the same worker used by the terminal. Its first update is Hello or Fatal.
    /// The worker holds guard through its final drain, releasing it before reporting the result.
    pub fn open(build: Build, guard: impl Send + 'static) -> Result<Self, RuntimeError> {
        let (down, commands) = mpsc::unbounded_channel();
        let (updates, back) = mpsc::channel(4097);
        Threaded::launch(build, commands, Output::Native { updates, commands: down.downgrade(), failure: Arc::default() }, guard)?;
        Ok(Self { down: Some(down), back: Some(back), next: 1, pending: 0, watches: Arc::new(tokio::sync::Semaphore::new(8)) })
    }

    /// Post without waiting. Match the returned number to Back::Reply. Close always goes through
    /// [Self::close], including when all request slots are occupied.
    pub fn post(&mut self, request: impl Into<Op>) -> Result<u64, RuntimeError> {
        let op = request.into();
        if matches!(op, Op::Close(_)) {
            return Err(RuntimeError::plain("Use close() to end the session and its worker."));
        }
        // Leave room to interrupt work even if all normal requests are still waiting.
        let control = matches!(
            op,
            Op::Cancel(_)
                | Op::StopJob(_)
                | Op::StopSlots(_)
                | Op::StopAside(_)
                | Op::StopSignIn(_)
                | Op::StopLoop(_)
                | Op::StopGoal(_)
                | Op::StopDaw(_)
        );
        let limit = if control { 72 } else { 64 };
        if self.pending >= limit {
            return Err(RuntimeError::plain("Read pending replies before sending more requests."));
        }
        let id = self.next;
        self.send(Down::Op { id, op })?;
        self.pending += 1;
        self.next += 1;
        Ok(id)
    }

    /// Receive details of one background job as it changes, or stop watching.
    pub fn watch_job(&self, job: Option<u32>) -> Result<(), RuntimeError> {
        let permit = self.watches.clone().try_acquire_owned().map_err(|_| RuntimeError::plain("Job watch requests are still pending."))?;
        self.send(Down::Watch { job, _permit: Some(permit) })
    }

    fn send(&self, message: Down) -> Result<(), RuntimeError> {
        if self.down.as_ref().is_some_and(|down| down.send(message).is_ok()) {
            Ok(())
        } else {
            Err(RuntimeError::plain("Kumi's session has ended"))
        }
    }

    /// Receive in order, including snapshots before the events and replies they describe. Safe to
    /// race against a UI command in select. Fatal and Ended finish all unanswered requests.
    pub async fn recv(&mut self) -> Option<Back> {
        let update = self.back.as_mut()?.recv().await.unwrap_or_else(|| Back::Fatal("Kumi's session stopped unexpectedly".into()));
        match &update {
            Back::Reply { .. } => self.pending -= 1,
            Back::Fatal(_) | Back::Ended { .. } => {
                self.close();
                // Closing the receiver would still deliver a buffered tail (e.g. Ended after a
                // failed build). Fatal and Ended are both terminal, even for a slow consumer.
                self.back.take();
            }
            _ => {}
        }
        Some(update)
    }

    /// Begin shutdown without blocking the UI. Keep receiving through Ended to know saves and
    /// cleanup finished. Dropping the handle also requests shutdown.
    pub fn close(&mut self) {
        if let Some(down) = self.down.take() {
            let _ = down.send(Down::Shutdown);
        }
    }
}

impl Drop for NativeSession {
    fn drop(&mut self) {
        self.close();
    }
}

impl Starting {
    /// The session, once its thread has built it. Why not, when it couldn't be built, or its thread panicked or ended
    /// first.
    pub async fn ready(self) -> Result<Rc<Threaded>, RuntimeError> {
        let Starting { down, mut back } = self;
        let (capabilities, snapshot) = match back.recv().await {
            Some(Back::Hello { capabilities, snapshot }) => (capabilities, snapshot),
            Some(Back::Fatal(why)) => return Err(RuntimeError::plain(why)),
            _ => return Err(RuntimeError::plain("its session ended before it was ready")),
        };
        let (ended, thread_end) = oneshot::channel();
        let threaded = Rc::new(Threaded {
            down: RefCell::new(Some(down)),
            capabilities,
            reads: RefCell::new(snapshot),
            job: RefCell::new(None),
            watched: Cell::new(None),
            waiting: RefCell::new(HashMap::new()),
            next: Cell::new(1),
            on_event: RefCell::new(None),
            unheard: RefCell::new(vec![]),
            heard: Rc::new(Notify::new()),
            on_fatal: RefCell::new(None),
            ended: RefCell::new(None),
            closing: Cell::new(false),
            thread_end: thread_end.shared(),
        });
        tokio::task::spawn_local(pump(Rc::downgrade(&threaded), back, threaded.heard.clone(), ended));
        Ok(threaded)
    }
}

impl Threaded {
    /// Where the session's ending goes, when it ends on its own (its thread panicked, or ended unasked): what it said.
    /// Kumi ends then. One that ended already is said at once.
    pub fn on_fatal(&self, fatal: Rc<dyn Fn(String)>) {
        *self.on_fatal.borrow_mut() = Some(fatal.clone());
        let ended = self.ended.borrow().clone();
        if let Some(why) = ended {
            fatal(why);
        }
    }
    /// Lets the session's thread end: what the session does as it ends is done, and what's still under way has its
    /// grace, before this returns. Whether everything finished in time: not when the thread ended without saying (a
    /// panic as it ended), or is still going past both. Requests after it say the session has ended.
    pub async fn close_thread(&self) -> bool {
        self.closing.set(true);
        self.down.borrow_mut().take();
        // A moment over both, for the thread's own last steps. Even if it never says it's ended, nobody waits
        // indefinitely for a reply.
        match tokio::time::timeout(ENDING + GRACE + Duration::from_millis(500), self.thread_end.clone()).await {
            Ok(Ok(drained)) => drained,
            _ => {
                self.waiting.borrow_mut().clear();
                false
            }
        }
    }
    fn id(&self) -> u64 {
        let id = self.next.get();
        self.next.set(id + 1);
        id
    }
    fn send_down(&self, message: Down) -> bool {
        self.down.borrow().as_ref().is_some_and(|down| down.send(message).is_ok())
    }
    fn end(&self, why: String) {
        *self.ended.borrow_mut() = Some(why.clone());
        // Whoever still waits hears why.
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        for (_, waiting) in waiting {
            let _ = waiting.send(Err(RuntimeError::plain(why.clone())));
        }
        let fatal = self.on_fatal.borrow().clone();
        if let Some(fatal) = fatal {
            fatal(why);
        }
    }
    /// An event to whatever listens, after what came before it; kept until something does.
    fn heard(&self, event: SessionEvent) {
        let on_event = self.on_event.borrow().clone();
        match on_event {
            Some(on_event) => on_event(event),
            None => self.unheard.borrow_mut().push(event),
        }
    }
    /// What came before anything listened, now that something does.
    fn hand_over_unheard(&self) {
        let Some(on_event) = self.on_event.borrow().clone() else { return };
        let unheard = std::mem::take(&mut *self.unheard.borrow_mut());
        for event in unheard {
            on_event(event);
        }
    }
}

/// What comes back from the session's thread, taken in order: an event to the front end, the reads stored, a reply to
/// whoever waits for it. A reply is handed over only once everything sent before it was. What came before anything
/// listened is handed over first once something does (`heard`).
async fn pump(threaded: Weak<Threaded>, mut back: mpsc::UnboundedReceiver<Back>, heard: Rc<Notify>, ended: oneshot::Sender<bool>) {
    let why = loop {
        let message = tokio::select! {
            biased;
            message = back.recv() => Some(message),
            _ = heard.notified() => None,
        };
        let Some(threaded) = threaded.upgrade() else { return };
        threaded.hand_over_unheard();
        let Some(message) = message else { continue };
        match message {
            Some(Back::Hello { .. }) => {}
            Some(Back::Event(event)) => threaded.heard(event),
            Some(Back::Snapshot(reads)) => *threaded.reads.borrow_mut() = reads,
            Some(Back::Job(job)) => *threaded.job.borrow_mut() = job,
            Some(Back::Reply { id, reply }) => {
                let waiting = threaded.waiting.borrow_mut().remove(&id);
                if let Some(waiting) = waiting {
                    let _ = waiting.send(reply);
                }
            }
            Some(Back::Fatal(why)) => break why,
            Some(Back::Ended { drained }) => {
                // Every reply that made it was delivered first. Drop the remaining senders so their callers
                // hear the session ended, even while the front end keeps its handle.
                threaded.waiting.borrow_mut().clear();
                let _ = ended.send(drained);
                return;
            }
            None if threaded.closing.get() => {
                threaded.waiting.borrow_mut().clear();
                return;
            }
            None => break "Kumi's session ended unasked".to_string(),
        }
    };
    if let Some(threaded) = threaded.upgrade() {
        threaded.end(why);
    }
}

#[async_trait(?Send)]
impl SessionHandle for Threaded {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }
    fn can_show(&self, kind: BodyKind) -> bool {
        self.reads.borrow().shows.contains(&kind)
    }
    fn status(&self) -> SessionStatus {
        self.reads.borrow().status.clone()
    }
    fn answering_fallback(&self) -> Option<String> {
        self.reads.borrow().answering_fallback.clone()
    }
    fn library(&self) -> Option<LibraryStatus> {
        self.reads.borrow().library.clone()
    }
    fn open_set(&self) -> Option<String> {
        self.reads.borrow().open_set.clone()
    }
    fn jobs(&self) -> Vec<JobStatus> {
        self.reads.borrow().jobs.clone()
    }
    /// The job's details, once its thread has sent them: asking for another job's watches that one instead.
    fn job(&self, id: u32) -> Option<JobDetail> {
        if self.watched.replace(Some(id)) != Some(id) {
            self.send_down(Down::Watch { job: Some(id), _permit: None });
        }
        self.job.borrow().as_ref().filter(|(at, _)| *at == id).map(|(_, detail)| detail.clone())
    }
    /// Its thread stops reading them.
    fn unwatch_job(&self) {
        if self.watched.take().is_some() {
            self.job.borrow_mut().take();
            self.send_down(Down::Watch { job: None, _permit: None });
        }
    }
    fn can_background(&self) -> bool {
        self.reads.borrow().can_background
    }
    fn models(&self) -> Option<ModelsView> {
        self.reads.borrow().models.clone()
    }
    // The model servers' names come in the models' view: a provider's name is a server's own.
    fn provider_name(&self, id: &str) -> String {
        let reads = self.reads.borrow();
        match reads.models.iter().flat_map(|view| &view.servers).find(|(server, _)| server == id) {
            Some((_, name)) => name.clone(),
            None => ProviderId::parse(id).map_or_else(|| id.into(), |provider| provider.row().name.into()),
        }
    }
    fn cloud_provider(&self, id: &str) -> Option<ProviderId> {
        let reads = self.reads.borrow();
        ProviderId::parse(id).filter(|_| !reads.models.iter().flat_map(|view| &view.servers).any(|(server, _)| server == id))
    }
    fn context_window(&self, model: &str) -> Option<f64> {
        self.reads.borrow().windows.iter().find(|(at, _)| at == model).map(|(_, window)| *window)
    }
    /// Everything the session says: what it said before anything listened comes first, once this thread is free.
    fn listen(&self, on_event: Rc<dyn Fn(SessionEvent)>) {
        *self.on_event.borrow_mut() = Some(on_event);
        if !self.unheard.borrow().is_empty() {
            self.heard.notify_one();
        }
    }
    async fn send(&self, op: Op) -> Result<Reply, RuntimeError> {
        if let Some(why) = self.ended.borrow().clone() {
            return Err(RuntimeError::plain(why));
        }
        let id = self.id();
        let (answered, answer) = oneshot::channel();
        self.waiting.borrow_mut().insert(id, answered);
        if !self.send_down(Down::Op { id, op }) {
            self.waiting.borrow_mut().remove(&id);
            return Err(RuntimeError::plain("Kumi's session has ended"));
        }
        answer.await.map_err(|_| RuntimeError::plain("Kumi's session ended before it answered"))?
    }
    /// Sent now; nobody waits for its reply, which is dropped as it comes.
    fn tell(&self, op: Op) {
        let id = self.id();
        self.send_down(Down::Op { id, op });
    }
}

// What crosses between the threads is Send, as the channels need: said here so a type that stops being one is named.
const _: () = {
    fn sent<T: Send>() {}
    #[allow(dead_code)]
    fn crosses() {
        sent::<Op>();
        sent::<Reply>();
        sent::<SessionEvent>();
        sent::<Snapshot>();
        sent::<JobDetail>();
        sent::<RuntimeError>();
        sent::<Build>();
    }
};
