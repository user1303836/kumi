//! A session on a thread of its own: a reply comes after every event sent before it, the reads are sent before what
//! changed them, a session that can't start (or panics as it starts) says why, a panic later ends the front end with
//! what it said (and whoever waits hears why), closing has its bound, the thread ends with its handle (the session's own
//! ending first, then what's under way within its grace), a stop before its aside still stops it, a job's details are
//! read for the one watched alone, while it's watched, and what the session said before anything listened comes first.
use async_trait::async_trait;
use futures::FutureExt;
use kumi_agent::core::{
    contracts::*,
    jobs::{JobDetail, JobStatus},
    protocol::{cloud_provider, op, provider_name, Capabilities, HandleSide, ModelsView, Op, Reply, SessionHandle},
    threaded::{Back, Build, Built, NativeSession, Threaded},
};
use kumi_ai::providers::ProviderId;
use kumi_common::abort::Signal;
use kumi_types::{
    contracts::{ChangeRecord, LibraryStatus},
    errors::RuntimeError,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

/// How the fake session behaves.
#[derive(Clone, Default)]
struct Ways {
    /// Its refresh panics: the DAW's read went wrong in a way nothing caught.
    refresh_panics: bool,
    /// Its answer panics.
    submit_panics: bool,
    /// It says something as it's built, before anything listens.
    says_as_built: bool,
    /// Set by what it does as its thread ends.
    ending: Option<Arc<AtomicBool>>,
    /// Its close leaves a task settling a moment longer, which sets this as it finishes.
    settles: Option<Arc<AtomicBool>>,
    /// Its close never finishes.
    close_hangs: bool,
    /// Set as it's dropped: its thread is ending.
    gone: Option<Arc<AtomicBool>>,
    /// How often a job's details were read.
    job_reads: Option<Arc<AtomicUsize>>,
}

/// A session that answers a message with a turn's events, built on the session's thread.
struct Answers {
    emit: Rc<dyn Fn(SessionEvent)>,
    status: RefCell<SessionStatus>,
    ways: Ways,
    /// What's said between replies, and what stops an aside.
    side: Rc<HandleSide>,
}

impl Drop for Answers {
    fn drop(&mut self) {
        if let Some(gone) = &self.ways.gone {
            gone.store(true, Ordering::SeqCst);
        }
    }
}

fn idle() -> SessionStatus {
    SessionStatus { state: TurnState::Idle, connection: ConnectionState::Connected, turns: 0, max_turns: None, observation: None }
}

/// What the session does, asked through its handle below.
impl Answers {
    async fn start(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
    async fn submit(&self, input: &str, _: Option<PinnedNode>) -> Result<(), RuntimeError> {
        if self.ways.submit_panics {
            panic!("the model's stream went wrong");
        }
        self.status.borrow_mut().state = TurnState::Running;
        (self.emit)(SessionEvent::State { state: TurnState::Running });
        (self.emit)(SessionEvent::Kernel(KernelEvent::Text { text: input.into() }));
        {
            let mut status = self.status.borrow_mut();
            status.state = TurnState::Idle;
            status.turns += 1;
        }
        (self.emit)(SessionEvent::TurnComplete { result: TurnResult { stop_reason: StopReason::Completed, usage: None }, elapsed_ms: 1 });
        (self.emit)(SessionEvent::State { state: TurnState::Idle });
        Ok(())
    }
    async fn refresh(&self) -> Result<(), RuntimeError> {
        if self.ways.refresh_panics {
            panic!("the DAW's read went wrong");
        }
        Ok(())
    }
    async fn new_conversation(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
    async fn cancel(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
    async fn close(&self) -> Result<(), RuntimeError> {
        if self.ways.close_hangs {
            std::future::pending::<()>().await;
        }
        if let Some(settled) = self.ways.settles.clone() {
            tokio::task::spawn_local(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                settled.store(true, Ordering::SeqCst);
            });
        }
        Ok(())
    }
    fn status(&self) -> SessionStatus {
        self.status.borrow().clone()
    }
    async fn undo(&self, _: Option<&str>) -> Result<Option<ChangeRecord>, RuntimeError> {
        Ok(None)
    }
    /// Until it's stopped.
    async fn aside(&self, _: &str, _: OnText, signal: Option<Signal>) -> Result<String, RuntimeError> {
        if let Some(signal) = signal {
            signal.cancelled().await;
        }
        Ok("stopped".into())
    }
    fn job(&self, id: u32) -> Option<JobDetail> {
        if let Some(reads) = &self.ways.job_reads {
            reads.fetch_add(1, Ordering::SeqCst);
        }
        (id == 3).then(|| {
            serde_json::from_value(serde_json::json!({
                "status": {"id": 3, "kind": "worker", "title": "Hear the mix", "state": "running", "whenDone": "tell",
                           "startedAt": 1, "steps": 0, "sources": 0},
                "asked": "Hear the mix",
                "steps": [],
            }))
            .unwrap()
        })
    }
}

/// The session as the core's thread reaches it: its own requests through its methods above, an aside through the
/// handle's side, and the rest not available here.
#[async_trait(?Send)]
impl SessionHandle for Answers {
    fn capabilities(&self) -> Capabilities {
        Capabilities { aside: true, jobs: true, ..Capabilities::default() }
    }
    fn can_show(&self, _: BodyKind) -> bool {
        false
    }
    fn status(&self) -> SessionStatus {
        Answers::status(self)
    }
    fn answering_fallback(&self) -> Option<String> {
        None
    }
    fn library(&self) -> Option<LibraryStatus> {
        None
    }
    fn open_set(&self) -> Option<String> {
        None
    }
    fn jobs(&self) -> Vec<JobStatus> {
        vec![]
    }
    fn job(&self, id: u32) -> Option<JobDetail> {
        Answers::job(self, id)
    }
    fn can_background(&self) -> bool {
        false
    }
    fn models(&self) -> Option<ModelsView> {
        None
    }
    fn provider_name(&self, id: &str) -> String {
        provider_name(None, id)
    }
    fn cloud_provider(&self, id: &str) -> Option<ProviderId> {
        cloud_provider(None, id)
    }
    fn context_window(&self, _: &str) -> Option<f64> {
        None
    }
    fn listen(&self, on_event: Rc<dyn Fn(SessionEvent)>) {
        self.side.listen(on_event);
    }
    async fn send(&self, op: Op) -> Result<Reply, RuntimeError> {
        Ok(match op {
            Op::Start(_) => Reply::Start(self.start().await?),
            Op::Submit(op::Submit { input, pinned, .. }) => Reply::Submit(self.submit(&input, pinned).await?),
            Op::Refresh(_) => Reply::Refresh(self.refresh().await?),
            Op::NewConversation(_) => Reply::NewConversation(self.new_conversation().await?),
            Op::Cancel(_) => Reply::Cancel(self.cancel().await?),
            Op::Close(_) => Reply::Close(self.close().await?),
            Op::Undo(op::Undo { id }) => Reply::Undo(self.undo(id.as_deref()).await?),
            Op::Aside(op::Aside { id, question }) => {
                Reply::Aside(self.side.aside(id, |on_text, signal| self.aside(&question, on_text, Some(signal))).await?)
            }
            Op::StopAside(op::StopAside { id }) => Reply::StopAside(self.side.stop_aside(id)),
            _ => return Err(RuntimeError::plain("Not available")),
        })
    }
    // The core's thread sends every request it's given: nothing is told to this session.
    fn tell(&self, op: Op) {
        let _ = self.send(op).now_or_never();
    }
}

fn answers(ways: Ways) -> Build {
    Box::new(move |emit| {
        async move {
            if ways.says_as_built {
                emit(SessionEvent::Notice { message: "built".into() });
            }
            let ending = ways.ending.clone().map(|ended| async move { ended.store(true, Ordering::SeqCst) }.boxed_local());
            Ok(Built { session: Rc::new(Answers { emit, status: RefCell::new(idle()), ways, side: HandleSide::new() }), ending })
        }
        .boxed_local()
    })
}

async fn spawned(ways: Ways) -> Rc<dyn SessionHandle> {
    Threaded::spawn(answers(ways)).await.unwrap()
}

fn local<F: std::future::Future<Output = ()>>(test: F) -> impl std::future::Future<Output = ()> {
    async move { tokio::task::LocalSet::new().run_until(test).await }
}

#[tokio::test(flavor = "current_thread")]
async fn a_reply_comes_after_every_event_sent_before_it() {
    local(async {
        // Many times: two channels, one for replies and one for events, would lose this race only sometimes.
        for _ in 0..200 {
            let session = spawned(Ways::default()).await;
            let seen = Rc::new(RefCell::new(vec![]));
            session.listen({
                let seen = seen.clone();
                Rc::new(move |event| seen.borrow_mut().push(event))
            });
            session.op(op::Submit { input: "louder".into(), pinned: None, attachments: vec![], references: vec![] }).await.unwrap();
            let seen = seen.borrow();
            assert!(seen.iter().any(|event| matches!(event, SessionEvent::TurnComplete { .. })), "{seen:?}");
            assert!(matches!(seen.last(), Some(SessionEvent::State { state: TurnState::Idle })), "{seen:?}");
        }
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_reads_are_sent_before_what_changed_them() {
    local(async {
        let session = spawned(Ways::default()).await;
        // At the event that said the answer began, the status read says so too, as it would in this thread.
        let read = Rc::new(RefCell::new(vec![]));
        let weak = Rc::downgrade(&session);
        session.listen({
            let read = read.clone();
            Rc::new(move |event| {
                if let (SessionEvent::State { state }, Some(session)) = (event, weak.upgrade()) {
                    read.borrow_mut().push((state, session.status().state));
                }
            })
        });
        session.op(op::Submit { input: "louder".into(), pinned: None, attachments: vec![], references: vec![] }).await.unwrap();
        assert_eq!(*read.borrow(), [(TurnState::Running, TurnState::Running), (TurnState::Idle, TurnState::Idle)]);
        // And once the reply came, what the request changed.
        assert_eq!(session.status().turns, 1);
        assert!(session.capabilities().aside && session.capabilities().jobs);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_session_that_cant_be_built_says_why() {
    local(async {
        let build: Build = Box::new(|_| async { Err(RuntimeError::plain("Kumi's database couldn't open")) }.boxed_local());
        let error = Threaded::spawn(build).await.err().expect("no session");
        assert_eq!(error.message(), "Kumi's database couldn't open");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_session_that_panics_as_it_is_built_says_so() {
    local(async {
        let build: Build = Box::new(|_| async { panic!("no room for the store") }.boxed_local());
        let error = Threaded::spawn(build).await.err().expect("no session");
        assert!(error.message().starts_with("no room for the store"), "{}", error.message());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_panic_on_the_sessions_thread_ends_the_front_end_with_what_it_said() {
    local(async {
        let threaded = Threaded::spawn(answers(Ways { refresh_panics: true, ..Default::default() })).await.unwrap();
        let ended = Rc::new(RefCell::new(None));
        threaded.on_fatal({
            let ended = ended.clone();
            Rc::new(move |why| *ended.borrow_mut() = Some(why))
        });
        let session: Rc<dyn SessionHandle> = threaded;
        session.tell(op::Refresh {}.into());
        for _ in 0..500 {
            if ended.borrow().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let ended = ended.borrow().clone().expect("the front end heard it ended");
        assert!(ended.starts_with("the DAW's read went wrong"), "{ended}");
        // What's asked after says so.
        let error = session.op(op::Refresh {}).await.err().expect("ended");
        assert!(error.message().starts_with("the DAW's read went wrong"), "{}", error.message());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn closing_waits_no_longer_than_its_bound() {
    local(async {
        tokio::time::pause();
        let session = spawned(Ways { close_hangs: true, ..Default::default() }).await;
        // The screen's close gives a session six seconds, whatever it's doing.
        let closed = tokio::time::timeout(Duration::from_secs(6), session.op(op::Close {})).await;
        assert!(closed.is_err(), "a close that never finishes is left at its bound");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_sessions_thread_ends_when_its_handle_goes() {
    local(async {
        let gone = Arc::new(AtomicBool::new(false));
        let session = spawned(Ways { gone: Some(gone.clone()), ..Default::default() }).await;
        session.op(op::Close {}).await.unwrap();
        drop(session);
        for _ in 0..500 {
            if gone.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("the session's thread didn't end with its handle");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_stop_that_comes_before_its_aside_still_stops_it_across_the_thread() {
    local(async {
        let session = spawned(Ways::default()).await;
        session.tell(op::StopAside { id: 7 }.into());
        let answer = tokio::time::timeout(Duration::from_secs(5), session.op(op::Aside { id: 7, question: "why?".into() })).await;
        assert_eq!(answer.expect("stopped").unwrap(), "stopped");
    })
    .await;
}

#[tokio::test]
async fn a_native_host_can_reopen_as_soon_as_it_hears_a_request_panicked() {
    let lease = Arc::new(());
    let held = Arc::downgrade(&lease);
    let mut host = NativeSession::open(answers(Ways { refresh_panics: true, ..Default::default() }), lease).unwrap();
    assert!(matches!(host.recv().await, Some(Back::Hello { .. })));
    host.post(op::Refresh {}).unwrap();
    assert!(matches!(host.recv().await, Some(Back::Fatal(why)) if why.starts_with("the DAW's read went wrong")));
    assert!(held.upgrade().is_none());
    assert!(host.recv().await.is_none());
}

#[tokio::test]
async fn a_stalled_native_host_is_told_it_fell_behind_and_the_worker_closes() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let build: Build = Box::new(move |emit| {
        async move {
            let mut built = answers(Ways::default())(emit.clone()).await?;
            tokio::task::spawn_local(async move {
                for _ in 0..4200 {
                    emit(SessionEvent::Notice { message: "update".into() });
                }
            });
            built.ending = Some(
                async move {
                    let _ = tx.send(());
                }
                .boxed_local(),
            );
            Ok(built)
        }
        .boxed_local()
    });
    let lease = Arc::new(());
    let held = Arc::downgrade(&lease);
    let mut host = NativeSession::open(build, lease).unwrap();
    rx.await.expect("the worker shut down without waiting on the host");
    assert!(matches!(host.recv().await, Some(Back::Hello { .. })));
    while let Some(update) = host.recv().await {
        if let Back::Fatal(why) = update {
            assert!(why.contains("stopped reading"));
            assert!(held.upgrade().is_none());
            assert!(host.recv().await.is_none());
            return;
        }
    }
    panic!("no overflow notice");
}

#[tokio::test]
async fn a_native_host_can_stop_asides_even_when_its_requests_are_full() {
    let mut host = NativeSession::open(answers(Ways::default()), ()).unwrap();
    assert!(matches!(host.recv().await, Some(Back::Hello { .. })));
    for id in 0..64 {
        host.post(op::Aside { id, question: "why?".into() }).unwrap();
    }
    assert!(host.post(op::Start {}).is_err());
    for id in 0..64 {
        let stop = host.post(op::StopAside { id }).unwrap();
        let (mut stopped, mut answered) = (false, false);
        while !(stopped && answered) {
            let Some(Back::Reply { id: request, reply }) = host.recv().await else { panic!("missing reply") };
            match reply.unwrap() {
                Reply::StopAside(()) if request == stop => stopped = true,
                Reply::Aside(text) if text == "stopped" => answered = true,
                _ => panic!("unexpected reply"),
            }
        }
    }
    host.close();
    assert!(matches!(host.recv().await, Some(Back::Ended { drained: true })));
}

#[tokio::test(flavor = "current_thread")]
async fn a_jobs_details_come_for_the_one_watched() {
    local(async {
        let session = spawned(Ways::default()).await;
        // Asked for first, it's watched: its details come once its thread has read them.
        assert!(session.job(3).is_none());
        for _ in 0..500 {
            if let Some(detail) = session.job(3) {
                assert_eq!(detail.asked, "Hear the mix");
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("the watched job's details never came");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_job_no_longer_shown_is_read_no_more() {
    local(async {
        let reads = Arc::new(AtomicUsize::new(0));
        let session = spawned(Ways { job_reads: Some(reads.clone()), ..Default::default() }).await;
        let submit = || session.op(op::Submit { input: "louder".into(), pinned: None, attachments: vec![], references: vec![] });
        // Watched, it's read as it's asked for, then again after each batch of events and replies.
        session.job(3);
        submit().await.unwrap();
        for _ in 0..500 {
            if reads.load(Ordering::SeqCst) >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(reads.load(Ordering::SeqCst) >= 2, "read again after a turn while it's watched");
        // Its panel closed: once what was under way is done, no batch reads it again.
        session.unwatch_job();
        submit().await.unwrap();
        let before = reads.load(Ordering::SeqCst);
        submit().await.unwrap();
        submit().await.unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), before);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_request_under_way_as_the_session_ends_hears_why() {
    local(async {
        let session = spawned(Ways { submit_panics: true, ..Default::default() }).await;
        let submit = op::Submit { input: "louder".into(), pinned: None, attachments: vec![], references: vec![] };
        let answer = tokio::time::timeout(Duration::from_secs(5), session.op(submit)).await.expect("the request heard the session ended");
        let error = answer.err().expect("ended");
        assert!(error.message().starts_with("the model's stream went wrong"), "{}", error.message());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_session_ends_its_own_way_before_its_thread_does() {
    local(async {
        let ended = Arc::new(AtomicBool::new(false));
        let threaded = Threaded::spawn(answers(Ways { ending: Some(ended.clone()), ..Default::default() })).await.unwrap();
        let fatal = Rc::new(Cell::new(false));
        threaded.on_fatal({
            let fatal = fatal.clone();
            Rc::new(move |_| fatal.set(true))
        });
        let session: Rc<dyn SessionHandle> = threaded.clone();
        session.op(op::Close {}).await.unwrap();
        assert!(threaded.close_thread().await, "everything finished within its grace");
        assert!(ended.load(Ordering::SeqCst), "the session's own ending ran before its thread ended");
        assert!(!fatal.get(), "an end the front end asked for isn't the session ending unasked");
        let error = session.op(op::Refresh {}).await.err().expect("ended");
        assert_eq!(error.message(), "Kumi's session has ended");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn what_is_still_under_way_as_the_thread_ends_has_its_grace_and_no_more() {
    local(async {
        let threaded = Threaded::spawn(answers(Ways { close_hangs: true, ..Default::default() })).await.unwrap();
        let session: Rc<dyn SessionHandle> = threaded.clone();
        // A close that never finishes, with a caller still waiting on the reply.
        let mut closing = std::pin::pin!(session.op(op::Close {}));
        assert!(futures::poll!(&mut closing).is_pending());
        assert!(!threaded.close_thread().await, "something was still under way");
        assert!(!threaded.close_thread().await, "a second caller hears the same outcome");
        assert!(closing.now_or_never().expect("the caller heard the thread ended").is_err());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn what_the_session_said_before_anything_listened_comes_first() {
    local(async {
        let session = spawned(Ways { says_as_built: true, ..Default::default() }).await;
        // Nothing listens yet, and this thread is free meanwhile: what the session said as it was built waits.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let seen = Rc::new(RefCell::new(vec![]));
        session.listen({
            let seen = seen.clone();
            Rc::new(move |event| seen.borrow_mut().push(event))
        });
        // (handed over once this thread is free, not as it listens: a screen listens as it's made)
        assert!(seen.borrow().is_empty());
        session.op(op::Submit { input: "louder".into(), pinned: None, attachments: vec![], references: vec![] }).await.unwrap();
        let seen = seen.borrow();
        assert!(matches!(seen.first(), Some(SessionEvent::Notice { message }) if message == "built"), "{seen:?}");
        assert!(matches!(seen.last(), Some(SessionEvent::State { state: TurnState::Idle })), "{seen:?}");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn what_a_close_leaves_settling_finishes_before_the_thread_ends() {
    local(async {
        let settled = Arc::new(AtomicBool::new(false));
        let threaded = Threaded::spawn(answers(Ways { settles: Some(settled.clone()), ..Default::default() })).await.unwrap();
        let session: Rc<dyn SessionHandle> = threaded.clone();
        session.op(op::Close {}).await.unwrap();
        assert!(!settled.load(Ordering::SeqCst), "still settling as close answers");
        assert!(threaded.close_thread().await, "it finished within its grace");
        assert!(settled.load(Ordering::SeqCst), "the thread ended only once it had");
    })
    .await;
}
