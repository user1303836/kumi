//! Bridge connection, reconnection, catalog refresh, and observation leases.
use super::{
    context::{self, ObservationError},
    focus::{start_focus_feed, FocusFeed, FocusFeedOptions},
    pins::pointed_pin,
    references::{LiveRefs, References},
    views::{self, ViewHost},
    BRIDGE_TOOLS,
};
use crate::references::{LiveBook, RefScheme};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use futures::{
    future::{LocalBoxFuture, Shared},
    FutureExt,
};
use indexmap::IndexMap;
use kumi_agent::{
    core::contracts::*,
    mcp::{
        allowed_tools::{AllowedTools, CallOptions},
        client::{self, McpEndpoint},
        types::CallToolResult,
    },
};
use kumi_common::{
    abort::{self, Signal, SignalExt},
    js::{json::stringify, number::to_string},
};
use kumi_types::contracts::*;
use kumi_types::{
    command::KUMI,
    errors::{FailureKind, KumiError, RuntimeError, SetupFailure},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    panic::{catch_unwind, AssertUnwindSafe},
    rc::{Rc, Weak},
    time::Duration,
};
use tokio::time::sleep;

/// How many changes of Live's playing a connection keeps.
const HEARD_KEPT: usize = 512;
/// How often a lost Live that still runs is looked for, and for how long, before the usual `reconnect_interval_ms`:
/// opening another Set, or a busy spell, brings its Remote Script back within seconds, and a look is a status read
/// through the bridge (or, with the bridge gone, a connect to the Remote Script's port that sends nothing).
const QUICK_LOOK_MS: u64 = 250;
const QUICK_LOOKS_MS: u64 = 60_000;

/// Concurrent reads share the original 32 × 256 first-page row allowance. Read
/// larger, potentially heavy projections alone. Keep the requested page size
/// and traversal budget intact because Live ties them to the cursor.
fn discovery_group_len(queries: &[(JsonObject, Vec<&str>)]) -> usize {
    const LIGHT: &[&str] =
        &["ref", "parentRef", "objectIdentity", "name", "color", "mediaKind", "clipRef", "empty", "sceneIndex", "kind", "start", "length"];
    // One slot covers up to 256 rows. Only known scalar fields can use four slots.
    let mut remaining = 32;
    for (index, (args, _)) in queries.iter().enumerate() {
        let limit = args.get("limit").and_then(Value::as_f64).unwrap_or(f64::INFINITY);
        let light = || {
            args.get("fields")
                .and_then(Value::as_array)
                .is_some_and(|fields| fields.iter().all(|field| field.as_str().is_some_and(|name| LIGHT.contains(&name))))
        };
        let cost = if (1.0..=256.0).contains(&limit) {
            1
        } else if (257.0..=1024.0).contains(&limit) && light() {
            4
        } else {
            32
        };
        if cost > remaining {
            return index;
        }
        remaining -= cost;
    }
    queries.len()
}

/// Two concurrent reads can see different objects at the same Live position within
/// one epoch. Check overlapping pages before stripping private fields and shortening
/// refs, including rows for which the reference book has no rediscovery evidence.
#[derive(Default)]
struct BatchRows(HashMap<String, JsonObject>);

impl BatchRows {
    fn check(&mut self, items: &[Value]) -> Result<(), ReadError> {
        for row in items {
            let Some(reference) = row.get("ref").and_then(Value::as_str) else { continue };
            let seen = self.0.entry(reference.to_owned()).or_default();
            for field in ["objectIdentity", "parentRef", "name", "className", "kumiTrack", "clipRef"] {
                let Some(value) = row.get(field) else { continue };
                if seen.entry(field).or_insert_with(|| value.clone()) != value {
                    return Err(observation("Live returned different objects at the same position. Refresh and read again."));
                }
            }
        }
        Ok(())
    }
}
/// A dropped link is looked for at once at most this often: a link that keeps dropping gets the usual pace.
const AT_ONCE_EVERY_MS: u64 = 60_000;

/// The first time at or after `since` in `heard` (each change of playing, oldest first) that Live played.
pub fn first_heard(heard: &VecDeque<(i64, bool)>, since: i64) -> Option<i64> {
    if heard.iter().rev().find(|(at, _)| *at <= since).is_some_and(|(_, playing)| *playing) {
        return Some(since);
    }
    heard.iter().find(|(at, playing)| *at > since && *playing).map(|(at, _)| *at)
}

pub const NO_CURRENT_LIVE:&str="Kumi has no current view of Live: it disconnected, or the Set changed. Kumi reconnects on its own when Live is back; tell the producer, and don't describe earlier readings as current.";
pub type Connect = Rc<dyn Fn(Signal) -> LocalBoxFuture<'static, Result<Rc<dyn McpEndpoint>, RuntimeError>>>;
pub struct ConnectionOptions {
    pub on_connection: ConnectionListener,
    pub bridge_config: Option<String>,
    pub connect: Option<Connect>,
    pub now: Option<Rc<dyn Fn() -> DateTime<Utc>>>,
    pub generation: Option<String>,
    pub on_dispatch: Option<Rc<dyn Fn(String)>>,
    pub on_focus: Option<Rc<dyn Fn(Option<LiveFocus>)>>,
    pub on_pointed: Option<Rc<dyn Fn(PinnedNode)>>,
    pub on_transport: Option<Rc<dyn Fn(Option<LiveTransport>)>>,
    pub focus_interval_ms: Option<u64>,
    pub reconnect_interval_ms: Option<u64>,
    /// A dropped link looked for at once, and a lost Live that still runs looked for every 250 ms for a minute
    /// (`keep_looking`); on unless a test turns it off (the TypeScript Kumi the connection oracle records had neither).
    pub quick_looks: Option<bool>,
    /// The owner retires HISTORY entries whose transactions belonged to the old bridge or Live epoch.
    pub on_retire: Option<Rc<dyn Fn(&str)>>,
    /// A Live restart lets the owner retry its Ears device setup.
    pub on_live_lost: Option<Rc<dyn Fn()>>,
    /// Whether Live's process is running: with it still running, losing Live means it's opening another
    /// Set, not that it closed. None: every loss counts as Live closing.
    pub live_running: Option<LiveRunning>,
}
pub type LiveRunning = Rc<dyn Fn() -> LocalBoxFuture<'static, bool>>;
impl ConnectionOptions {
    pub fn new(on_connection: ConnectionListener) -> Self {
        Self {
            on_connection,
            bridge_config: None,
            connect: None,
            now: None,
            generation: None,
            on_dispatch: None,
            on_focus: None,
            on_pointed: None,
            on_transport: None,
            focus_interval_ms: None,
            reconnect_interval_ms: None,
            quick_looks: None,
            on_retire: None,
            on_live_lost: None,
            live_running: None,
        }
    }
}
#[derive(Debug)]
pub enum ReadError {
    Observation(ObservationError),
    Other(RuntimeError),
}
impl From<ObservationError> for ReadError {
    fn from(e: ObservationError) -> Self {
        Self::Observation(e)
    }
}
impl From<RuntimeError> for ReadError {
    fn from(e: RuntimeError) -> Self {
        match e {
            RuntimeError::Observation(message) => Self::Observation(ObservationError(message)),
            e => Self::Other(e),
        }
    }
}
impl From<kumi_common::abort::Aborted> for ReadError {
    fn from(_: kumi_common::abort::Aborted) -> Self {
        Self::Other(RuntimeError::Aborted)
    }
}
impl From<ReadError> for RuntimeError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Observation(e) => e.into(),
            ReadError::Other(e) => e,
        }
    }
}
fn observation(message: &str) -> ReadError {
    ReadError::Observation(ObservationError(message.into()))
}
type Closing = Shared<LocalBoxFuture<'static, Result<(), RuntimeError>>>;
pub struct LiveConnection {
    options: ConnectionOptions,
    weak: Weak<Self>,
    pub generation: String,
    pub lifetime: Signal,
    pub references: RefCell<References>,
    endpoint: RefCell<Option<Rc<dyn McpEndpoint>>>,
    tools: RefCell<Option<AllowedTools>>,
    unlisten: RefCell<Vec<Box<dyn Fn()>>>,
    focus: RefCell<Option<FocusFeed>>,
    pub closed: Cell<bool>,
    pub closing_started: Cell<bool>,
    pub started: Cell<bool>,
    pub available: Cell<bool>,
    pub lost: Cell<bool>,
    pub lease: Cell<u64>,
    pub epoch: Cell<Option<f64>>,
    pub set: RefCell<Option<String>>,
    pub last_epoch: Cell<Option<f64>>,
    pub reconnected: Cell<bool>,
    /// How many structure changes Live has told of (tracks, returns or scenes added, removed or moved).
    pub structure_events: Cell<u64>,
    /// Endpoints attached so far: Live's events between two of them reach no one.
    pub attachments: Cell<u64>,
    /// Whether the endpoint attached passes Live's events on, and whether Live took the subscription.
    listening: Cell<bool>,
    hearing: Cell<bool>,
    lost_epoch: Cell<Option<f64>>,
    /// Why Live was last lost, for what the reconnection says.
    lost_cause: Cell<Option<DisconnectCause>>,
    /// Until when (ms) losing Live with it still running is a Set switch Kumi asked for.
    expect_set_until: Cell<i64>,
    looking: Cell<bool>,
    watcher: RefCell<Option<Signal>>,
    last_fresh_bridge: Cell<i64>,
    /// When a dropped link was last looked for at once (`look_at_once`).
    looked_at_once: Cell<Option<std::time::Instant>>,
    closing: RefCell<Option<Closing>>,
    subscribed: Cell<bool>,
    transport_events: Cell<bool>,
    transport_reading: Cell<bool>,
    transport_again: Cell<bool>,
    transport_timer: RefCell<Option<Signal>>,
    bar_beats: Cell<Option<f64>>,
    transport_reads: Cell<u64>,
    last_transport: RefCell<String>,
    /// When Live was heard playing: each time that changed (ms, and whether it was), newest last.
    heard: RefCell<VecDeque<(i64, bool)>>,
}
impl LiveConnection {
    pub fn new(options: ConnectionOptions) -> Rc<Self> {
        Rc::new_cyclic(|weak| Self {
            generation: options.generation.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            options,
            weak: weak.clone(),
            lifetime: Signal::new(),
            references: RefCell::new(References::default()),
            endpoint: RefCell::new(None),
            tools: RefCell::new(None),
            unlisten: RefCell::new(Vec::new()),
            focus: RefCell::new(None),
            closed: Cell::new(false),
            closing_started: Cell::new(false),
            started: Cell::new(false),
            available: Cell::new(false),
            lost: Cell::new(false),
            lease: Cell::new(0),
            epoch: Cell::new(None),
            set: RefCell::new(None),
            last_epoch: Cell::new(None),
            reconnected: Cell::new(false),
            structure_events: Cell::new(0),
            attachments: Cell::new(0),
            listening: Cell::new(false),
            hearing: Cell::new(false),
            lost_epoch: Cell::new(None),
            lost_cause: Cell::new(None),
            expect_set_until: Cell::new(0),
            looking: Cell::new(false),
            watcher: RefCell::new(None),
            last_fresh_bridge: Cell::new(0),
            looked_at_once: Cell::new(None),
            closing: RefCell::new(None),
            subscribed: Cell::new(false),
            transport_events: Cell::new(false),
            transport_reading: Cell::new(false),
            transport_again: Cell::new(false),
            transport_timer: RefCell::new(None),
            bar_beats: Cell::new(None),
            transport_reads: Cell::new(0),
            last_transport: RefCell::new(String::new()),
            heard: RefCell::new(VecDeque::new()),
        })
    }
    pub fn now(&self) -> DateTime<Utc> {
        self.options.now.as_ref().map(|f| f()).unwrap_or_else(Utc::now)
    }
    pub fn iso_now(&self) -> String {
        self.now().to_rfc3339_opts(SecondsFormat::Millis, true)
    }
    pub fn tools(&self) -> Option<AllowedTools> {
        self.tools.borrow().clone()
    }
    pub fn invalidate(&self) {
        self.references.borrow_mut().invalidate();
        self.epoch.set(None);
        self.lease.set(self.lease.get() + 1);
    }
    pub fn discard_reads(&self) {
        let mut book = self.references.borrow_mut();
        book.drop_refs();
        book.cursors.clear();
    }
    pub fn assert_lease(&self, lease: u64, signal: &Signal) -> Result<(), ReadError> {
        signal.check()?;
        self.lifetime.check()?;
        if self.closed.get() || lease != self.lease.get() {
            return Err(observation("Observation changed; late result discarded"));
        }
        Ok(())
    }
    pub fn changed(&self) -> ReadError {
        self.invalidate();
        (self.options.on_connection)(ConnectionState::Error, None);
        observation("Live epoch or Set identity changed; result discarded. Refresh before continuing.")
    }
    pub fn assert_epoch(&self, actual: Option<&Value>, expected: f64) -> Result<(), ReadError> {
        if actual.and_then(Value::as_f64) != Some(expected) {
            Err(self.changed())
        } else {
            Ok(())
        }
    }
    /// Whether Live's events reach Kumi now: Live took the subscription, through an endpoint that passes them on.
    pub fn hears_live(&self) -> bool {
        self.hearing.get() && self.listening.get()
    }
    pub fn register_rows(&self, kind: &str, rows: &[JsonObject], args: &JsonObject, next: Option<&str>) -> Result<(), ReadError> {
        let result = self.references.borrow_mut().register_rows(kind, rows, args, next);
        if let Err(error) = result {
            if error.invalidate {
                self.invalidate();
            }
            return Err(error.error.into());
        }
        if let (Some(epoch), Some(set)) = (self.epoch.get(), self.set.borrow().as_ref()) {
            LiveRefs::remember(&mut self.references.borrow_mut(), (self.attachments.get(), epoch, set.clone()), kind, rows);
        }
        Ok(())
    }

    /// Recover retired names in a change by discovery in this turn. Only a unique, complete match in the same
    /// Set, on the same connection, can supply a ref. Anything else goes through the usual stale-ref refusal.
    pub(crate) async fn rediscover_for_change(
        &self,
        input: &mut JsonObject,
        made: &IndexMap<String, String>,
        original: Signal,
    ) -> Result<bool, ReadError> {
        let (Some(epoch), Some(set)) = (self.epoch.get(), self.set.borrow().clone()) else { return Ok(false) };
        let scope = (self.attachments.get(), epoch, set);
        // The same name can occur throughout a batch (e.g. writing several clips to one track).
        // Walk the same rows as require_fresh_references and read each missing object just once.
        fn collect<'a>(book: &References, row: &'a mut JsonObject, depth: usize, names: &mut IndexMap<String, Vec<&'a mut String>>) {
            for (field, value) in row {
                match value {
                    Value::String(name) if book.scheme.reference_fields().contains(field) => {
                        names.entry(name.clone()).or_default().push(name);
                    }
                    Value::Array(items) if depth < 2 => {
                        for child in items.iter_mut().filter_map(Value::as_object_mut) {
                            collect(book, child, depth + 1, names);
                        }
                    }
                    _ => {}
                }
            }
        }
        let pending = {
            let book = self.references.borrow();
            let mut names = IndexMap::new();
            collect(&book, input, 0, &mut names);
            let mut pending = Vec::new();
            for (name, slots) in names {
                let name = name.strip_prefix('@').and_then(|label| made.get(label)).cloned().unwrap_or(name);
                let long = book.lengthen(&json!({"ref":name}));
                if book.refs.contains_key(long["ref"].as_str().unwrap()) {
                    continue;
                }
                let Some(seen) = book.scheme.rediscover(&scope, &name) else { return Ok(false) };
                pending.push((name, slots, seen));
            }
            pending
        };
        if pending.is_empty() || !self.available.get() || self.lost.get() || !self.has("live_discover") {
            return Ok(false);
        }
        let lease = self.lease.get();
        let signal = abort::any([original, self.lifetime.clone()]);
        self.assert_lease(lease, &signal)?;
        let args = views::object(json!({"kind":"set","fields":["ref","objectIdentity"],"limit":1}));
        let read = self.call("live_discover", args, signal.clone()).await?;
        self.assert_lease(lease, &signal)?;
        let page = context::discovery_payload(&read, "set", epoch)?;
        let rows = object_rows(&views::rows(&page))?;
        if rows.len() != 1 || page["truncated"] != false || context::set_identity(&rows[0])? != scope.2 {
            return Err(self.changed());
        }
        if !rows[0].get("objectIdentity").and_then(Value::as_str).is_some_and(|id| !id.is_empty()) {
            return Ok(false);
        }
        let mut refreshed = false;
        for (name, slots, seen) in pending {
            let mut fields = vec!["ref", "parentRef", "objectIdentity", "name"];
            if seen.kind.ends_with("track") {
                fields.push("kumiTrack");
            } else if seen.kind == "device" {
                fields.push("className");
            }
            let mut args = views::object(json!({
                "kind":seen.kind, "filter":{"objectIdentity":seen.identity}, "limit":2, "budget":self.whole_budget(),
                "fields":fields
            }));
            if let Some(parent) = &seen.parent {
                args.insert("parent".into(), json!(parent));
            }
            let read = views::pages(self, args.clone(), signal.clone()).await?;
            self.assert_lease(lease, &signal)?;
            if read.is_error == Some(true) {
                continue;
            }
            let page = context::discovery_payload(&read, &seen.kind, epoch)?;
            let rows = object_rows(&views::rows(&page))?;
            let [row] = rows.as_slice() else { continue };
            let Some(reference) = row.get("ref").and_then(Value::as_str) else { continue };
            if page["truncated"] != false
                || next_cursor(&page).is_some()
                || !seen.matches(row, true)
                || !reference.starts_with(&format!("{}:", to_string(epoch)))
                || self.references.borrow().scheme.kind_of(reference) != name.split_once(':').map(|(kind, _)| kind)
                || kumi_common::js::string::utf16_len(reference) > 256
            {
                continue;
            }
            self.register_rows(&seen.kind, &rows, &args, None)?;
            let fresh = self.references.borrow_mut().short_ref(reference);
            for slot in slots {
                slot.clone_from(&fresh);
            }
            refreshed = true;
        }
        Ok(refreshed)
    }

    async fn open_endpoint(&self, signal: Signal) -> Result<Rc<dyn McpEndpoint>, RuntimeError> {
        if let Some(connect) = &self.options.connect {
            return connect(signal).await;
        }
        let path = self
            .options
            .bridge_config
            .as_ref()
            .ok_or_else(|| RuntimeError::plain("Bridge configuration is required; choose explicit inference-only mode otherwise"))?;
        let dispatch = self.options.on_dispatch.clone().map(|f| Rc::new(move |name: &str| f(name.into())) as Rc<dyn Fn(&str)>);
        // The bridge this Kumi brings: in the app's bridge/package, or beside kumi (a checkout's build, an app from
        // before the bridge moved into its package). It runs in its own folder, where its worker and extension are.
        let entry = crate::app::bridge_setup::bundled_bridge_binary().map(std::path::PathBuf::from);
        client::connect_mcp(client::Options {
            signal,
            bridge_config: Some(path.into()),
            allow_tools: BRIDGE_TOOLS.clone(),
            on_dispatch: dispatch,
            bridge: Some(client::BridgeDescriptor::ABLETON),
            cwd: entry.as_ref().and_then(|entry| entry.parent().map(std::path::Path::to_path_buf)),
            entry,
            ..Default::default()
        })
        .await
    }
    pub async fn start(&self, signal: Signal) -> Result<(), RuntimeError> {
        if self.closed.get() || self.started.get() {
            return Err(RuntimeError::plain("Integration cannot be started again"));
        }
        self.started.set(true);
        (self.options.on_connection)(ConnectionState::Connecting, None);
        let signal = abort::any([signal, self.lifetime.clone()]);
        let result = async {
            let fresh = self.open_endpoint(signal.clone()).await?;
            if signal.aborted() || self.closed.get() {
                fresh.close().await?;
                signal.check()?;
                return Err(RuntimeError::plain("Connection closed"));
            }
            self.attach(fresh);
            self.available.set(true);
            Ok::<_, RuntimeError>(())
        }
        .await;
        if let Err(error) = result {
            (self.options.on_connection)(ConnectionState::Error, None);
            // Live still running the bridge it loaded before an update: restart Live, not another update, in the
            // bridge's own words. Anything else gets the usual way back after an update, with what the bridge said.
            let said = error.to_string();
            if said.contains(kumi_common::bridge::ANOTHER_BRIDGE) {
                return Err(KumiError::new(FailureKind::Daw, said).with_setup(SetupFailure::RestartDaw).into());
            }
            let cause = said.strip_prefix("Kumi's bridge didn't start: ").map(|cause| format!(" ({cause})")).unwrap_or_default();
            let message = format!("Kumi couldn't start its bridge to Live{cause}. After updating Kumi, Live's part needs updating too: quit Live, then run {} bridge. Otherwise: {} doctor",*KUMI,*KUMI);
            return Err(KumiError::new(FailureKind::Daw, message).into());
        }
        Ok(())
    }
    fn attach(&self, endpoint: Rc<dyn McpEndpoint>) {
        *self.endpoint.borrow_mut() = Some(endpoint.clone());
        *self.tools.borrow_mut() = Some(AllowedTools::with_model_tools(
            endpoint.clone(),
            &kumi_agent::mcp::allowed_tools::MODEL_TOOLS,
            BRIDGE_TOOLS.iter().cloned().collect::<HashSet<_>>(),
        ));
        let weak = self.weak.clone();
        self.unlisten.borrow_mut().push(endpoint.on_disconnect(Rc::new(move || {
            if let Some(this) = weak.upgrade() {
                this.lose_access();
            }
        })));
        if let Some(feed) = self.focus.borrow_mut().take() {
            feed.stop();
        }
        if let Some(on_focus) = &self.options.on_focus {
            let read_endpoint = endpoint.clone();
            let weak = self.weak.clone();
            let on_failure = Rc::new(move || {
                let Some(this) = weak.upgrade() else { return };
                if this.lost.get() {
                    return;
                }
                tokio::task::spawn_local(async move {
                    if let Ok(status) = this.read_status(abort::timeout(1500)).await {
                        if status.get("connected") == Some(&Value::Bool(false)) {
                            this.lose_live();
                        }
                    }
                });
            });
            *self.focus.borrow_mut() = Some(start_focus_feed(FocusFeedOptions {
                read: Rc::new(move |signal| {
                    let endpoint = read_endpoint.clone();
                    async move { endpoint.call("live_discover", views::object(json!({"kind":"selection","limit":1})), signal).await }
                        .boxed_local()
                }),
                // The app reads the neutral fields: Live's presentation fills them from what the feed read.
                on_focus: {
                    let on_focus = on_focus.clone();
                    Rc::new(move |focus: Option<LiveFocus>| {
                        on_focus(focus.map(|mut focus| {
                            super::presentation::fill_focus(&mut focus);
                            focus
                        }))
                    })
                },
                on_failure: Some(on_failure),
                interval_ms: self.options.focus_interval_ms.filter(|n| *n != 0),
                timeout_ms: None,
            }));
        }
        self.subscribed.set(false);
        self.hearing.set(false);
        self.attachments.set(self.attachments.get() + 1);
        self.listening.set(endpoint.has_on_live_event());
        if endpoint.has_on_live_event() {
            let weak = self.weak.clone();
            self.unlisten.borrow_mut().push(endpoint.on_live_event(Rc::new(move |event| {
                if let Some(this) = weak.upgrade() {
                    this.live_event(event);
                }
            })));
        }
    }
    pub async fn ensure_catalog(&self, signal: Signal) -> Result<(), ReadError> {
        let Some(tools) = self.tools() else { return Ok(()) };
        if tools.is_valid() {
            return Ok(());
        }
        if tools.refresh(signal.clone()).await.is_err() {
            signal.check()?;
            tools.refresh(signal).await?;
        }
        Ok(())
    }
    pub async fn read_status(&self, signal: Signal) -> Result<JsonObject, ReadError> {
        self.ensure_catalog(signal.clone()).await?;
        if !self.has("live_status") {
            return Err(observation("Live status capability is unavailable"));
        }
        Ok(context::status_payload(&self.call("live_status", JsonObject::new(), signal).await?)?)
    }
    pub async fn guard_epoch(&self, signal: Signal, epoch: f64, lease: u64) -> Result<JsonObject, ReadError> {
        let status = self.read_status(signal.clone()).await?;
        self.assert_lease(lease, &signal)?;
        if status.get("connected") != Some(&Value::Bool(true)) {
            self.lose_live();
            return Err(observation("No Live access; current observations were discarded"));
        }
        self.assert_epoch(status.get("epoch"), epoch)?;
        Ok(status)
    }
    fn stop_timer(timer: &RefCell<Option<Signal>>) {
        if let Some(signal) = timer.borrow_mut().take() {
            signal.cancel();
        }
    }
    fn stop_focus(&self) {
        if let Some(feed) = self.focus.borrow().as_ref() {
            feed.stop();
        }
    }
    pub fn lose_access(&self) {
        if self.closed.get() || self.closing_started.get() || (self.lost.get() && !self.available.get()) {
            return;
        }
        self.available.set(false);
        self.stop_focus();
        Self::stop_timer(&self.transport_timer);
        self.report_transport(None);
        if !self.lost.replace(true) {
            self.lost_epoch.set(self.last_epoch.get());
            self.invalidate();
            (self.options.on_connection)(ConnectionState::Disconnected, Some(DisconnectCause::Bridge));
        }
        // Live is most likely still there when only the link dropped (the bridge's process ended): look now.
        let at_once = self.options.quick_looks.unwrap_or(true) && self.look_at_once();
        self.keep_looking(at_once, false);
    }
    /// Kumi is about to ask Live for another Set (a new one, or one to open): losing Live in the next
    /// `for_ms` with it still running is that switch, and the request that asked carries on.
    pub fn expect_set_change(&self, for_ms: i64) {
        self.expect_set_until.set(Utc::now().timestamp_millis() + for_ms);
    }
    /// A switch Kumi asked for that didn't happen (cancelled, refused, timed out) or is over: the next one is
    /// the producer's (#188).
    pub fn forget_set_change(&self) {
        self.expect_set_until.set(0);
    }
    /// Live is back after being lost (or was never lost).
    pub fn is_back(&self) -> bool {
        !self.lost.get() && self.available.get()
    }
    pub fn lose_live(&self) {
        if self.closed.get() || self.closing_started.get() || self.lost.replace(true) {
            return;
        }
        self.lost_epoch.set(self.last_epoch.get());
        // Live closing until the probe says otherwise: a Live back before it answers is said as such.
        self.lost_cause.set(Some(DisconnectCause::Live));
        self.invalidate();
        Self::stop_timer(&self.transport_timer);
        self.report_transport(None);
        self.keep_looking(false, false);
        let Some(running) = self.options.live_running.clone() else {
            self.live_gone(DisconnectCause::Live);
            return;
        };
        // Live still running means its Remote Script went away while it opens another Set (#188), unless the
        // Remote Script is still listening: then Live is only busy, too slow to answer (#256). Ask before saying
        // what happened. A reconnection in the meantime has said so already.
        let weak = self.weak.clone();
        tokio::task::spawn_local(async move {
            let running = running().await;
            let Some(this) = weak.upgrade() else { return };
            if !this.lost.get() || this.closed.get() {
                return;
            }
            let cause = if !running {
                DisconnectCause::Live
            } else if Utc::now().timestamp_millis() <= this.expect_set_until.get() {
                DisconnectCause::AskedSet
            } else if this.remote_script_listening().await {
                DisconnectCause::Busy
            } else {
                DisconnectCause::Set
            };
            if !this.lost.get() || this.closed.get() {
                return;
            }
            // Still running: its Remote Script comes back once the other Set is open (or Live is less busy).
            if running {
                this.keep_looking(false, true);
            }
            this.live_gone(cause);
        });
    }
    fn live_gone(&self, cause: DisconnectCause) {
        self.lost_cause.set(Some(cause));
        (self.options.on_connection)(ConnectionState::Disconnected, Some(cause));
        if let Some(callback) = &self.options.on_live_lost {
            callback();
        }
    }
    /// Look for Live every `reconnect_interval_ms` until it's back. `at_once`: the first look now (a link that dropped,
    /// with Live likely still there). `quickly`: every [`QUICK_LOOK_MS`] for [`QUICK_LOOKS_MS`] first (a Live still
    /// running, whose Remote Script comes back within seconds once its other Set is open or it's less busy). Both only
    /// with `quick_looks` on, as it is unless a test turns it off.
    fn keep_looking(&self, at_once: bool, quickly: bool) {
        Self::stop_timer(&self.watcher);
        let stop = Signal::new();
        *self.watcher.borrow_mut() = Some(stop.clone());
        let weak = self.weak.clone();
        let interval = self.options.reconnect_interval_ms.unwrap_or(2000).max(1);
        let quick = self.options.quick_looks.unwrap_or(true);
        let quick_until = (quick && quickly).then(|| std::time::Instant::now() + Duration::from_millis(QUICK_LOOKS_MS));
        let pace = move || match quick_until {
            Some(until) if std::time::Instant::now() < until => QUICK_LOOK_MS.min(interval),
            _ => interval,
        };
        let mut wait = if quick && at_once { 0 } else { pace() };
        tokio::task::spawn_local(async move {
            loop {
                tokio::select! {biased;_=stop.cancelled()=>break,_=sleep(Duration::from_millis(wait))=>{let Some(this)=weak.upgrade() else{break};tokio::task::spawn_local(async move{this.look_for_live().await;});}}
                wait = pace();
            }
        });
    }
    /// Whether a dropped link gets its look at once: not when the last one that did was less than [`AT_ONCE_EVERY_MS`]
    /// ago, so a link that keeps dropping is looked for at the usual pace rather than reconnected as fast as it drops.
    fn look_at_once(&self) -> bool {
        let now = std::time::Instant::now();
        let last = self.looked_at_once.get();
        if last.is_some_and(|last| now.duration_since(last) < Duration::from_millis(AT_ONCE_EVERY_MS)) {
            return false;
        }
        self.looked_at_once.set(Some(now));
        true
    }
    /// After a read Live didn't answer in time: whether Live is only busy (its Remote Script still listening), and
    /// if so, waits up to `for_ms` for it to answer again. True once it does (#256).
    pub async fn waited_for_busy_live(&self, signal: &Signal, for_ms: u64) -> bool {
        if self.closed.get() || !self.remote_script_listening().await {
            return false;
        }
        let until = std::time::Instant::now() + Duration::from_millis(for_ms);
        while std::time::Instant::now() < until && !signal.is_cancelled() && !self.closed.get() {
            let asked = abort::any([signal.clone(), self.lifetime.clone(), abort::timeout(6_000)]);
            if let Ok(status) = self.read_status(asked).await {
                if status.get("connected") == Some(&Value::Bool(true)) {
                    return true;
                }
            }
            tokio::select! { _ = signal.cancelled() => return false, _ = sleep(Duration::from_millis(1_000)) => {} }
        }
        false
    }
    async fn remote_script_listening(&self) -> bool {
        let Some(path) = &self.options.bridge_config else { return false };
        let Ok(bytes) = std::fs::read(path) else { return false };
        let Ok(config) = serde_json::from_slice::<Value>(&bytes) else { return false };
        let Some(host) = config["bridge"]["host"].as_str().filter(|host| ["127.0.0.1", "localhost", "::1"].contains(host)) else {
            return false;
        };
        let Some(port) = config["bridge"]["port"].as_f64().filter(|n| n.fract() == 0. && *n >= 0. && *n <= 65535.) else { return false };
        matches!(tokio::time::timeout(Duration::from_millis(500), tokio::net::TcpStream::connect((host, port as u16))).await, Ok(Ok(_)))
    }
    pub async fn look_for_live(&self) {
        if self.closed.get() || !self.lost.get() || self.looking.replace(true) {
            return;
        }
        let _ = async {
            let answering = if self.available.get() {
                let status = self.read_status(abort::any([self.lifetime.clone(), abort::timeout(1500)])).await?;
                if status.get("connected") == Some(&Value::Bool(true)) {
                    self.back(status.get("epoch").and_then(Value::as_f64) != self.lost_epoch.get(), false);
                    return Ok::<_, ReadError>(());
                }
                status.get("reason").and_then(Value::as_str) == Some("remote-bridge-or-live-epoch-changed")
                    || self.remote_script_listening().await
            } else {
                self.remote_script_listening().await
            };
            let now = Utc::now().timestamp_millis();
            if !answering && now - self.last_fresh_bridge.get() < 30_000 {
                return Ok(());
            }
            self.last_fresh_bridge.set(now);
            let signal = abort::any([self.lifetime.clone(), abort::timeout(20_000)]);
            let fresh = self.open_endpoint(signal.clone()).await?;
            let status = match fresh.call("live_status", JsonObject::new(), signal).await {
                Ok(read) => context::status_payload(&read).ok(),
                Err(_) => None,
            };
            let ready = status.as_ref().is_some_and(|s| s.get("connected") == Some(&Value::Bool(true)));
            if !ready || self.closed.get() || !self.lost.get() {
                let _ = fresh.close().await;
                return Ok(());
            }
            let old = self.tools();
            for remove in self.unlisten.borrow_mut().drain(..) {
                remove();
            }
            self.attach(fresh);
            self.available.set(true);
            if let Some(old) = old {
                tokio::task::spawn_local(async move {
                    let _ = old.close().await;
                });
            }
            self.back(status.as_ref().and_then(|s| s.get("epoch")).and_then(Value::as_f64) != self.lost_epoch.get(), true);
            Ok(())
        }
        .await;
        self.looking.set(false);
    }
    fn back(&self, restarted: bool, fresh_bridge: bool) {
        Self::stop_timer(&self.watcher);
        // A Live taken for busy that comes back with another Set did open one: said as such, so the request that
        // carried on through it stops there (#188).
        let busy = self.lost_cause.get() == Some(DisconnectCause::Busy);
        let cause = match self.lost_cause.take() {
            Some(DisconnectCause::Busy) if restarted => Some(DisconnectCause::Set),
            cause => cause,
        };
        if let Some(retire) = &self.options.on_retire {
            if restarted && matches!(cause, Some(DisconnectCause::Set | DisconnectCause::AskedSet)) {
                retire("Live opened another Set since, so Kumi can't undo this; it's in the earlier Set if that was saved.");
            } else if restarted {
                retire("Live restarted since, so Kumi can't undo this; it's in the Set only if the Set was saved.");
            } else if fresh_bridge {
                retire("Kumi's link to Live restarted since, so Kumi can't undo this; Live's own undo still can.");
            }
        }
        self.lost.set(false);
        self.reconnected.set(true);
        // Busy, and the same Live and Set now: the request that waited has Live's view again (its references were
        // given up with it, so it discovers again), rather than none until the producer's next message.
        if busy && !restarted && !fresh_bridge {
            self.epoch.set(self.lost_epoch.get());
        }
        (self.options.on_connection)(ConnectionState::Connected, (busy && restarted).then_some(DisconnectCause::Set));
    }
    pub fn notify_connected(&self) {
        (self.options.on_connection)(ConnectionState::Connected, None);
    }
    /// Stop reconnecting while the integration writes its final bounded project snapshot.
    pub fn prepare_close(&self) {
        self.closing_started.set(true);
        Self::stop_timer(&self.watcher);
    }
    pub fn close(&self) -> Closing {
        if let Some(closing) = self.closing.borrow().clone() {
            return closing;
        }
        self.prepare_close();
        self.closed.set(true);
        self.available.set(false);
        self.lifetime.cancel();
        self.invalidate();
        self.stop_focus();
        Self::stop_timer(&self.transport_timer);
        for remove in self.unlisten.borrow_mut().drain(..) {
            remove();
        }
        let tools = self.tools();
        let endpoint = self.endpoint.borrow().clone();
        let closing = async move {
            if let Some(tools) = tools {
                tools.close().await
            } else if let Some(endpoint) = endpoint {
                endpoint.close().await
            } else {
                Ok(())
            }
        }
        .boxed_local()
        .shared();
        *self.closing.borrow_mut() = Some(closing.clone());
        closing
    }
    pub async fn subscribe(&self, signal: Signal) {
        if self.subscribed.get() || !self.has("live_subscribe") {
            self.spawn_transport();
            return;
        }
        self.subscribed.set(true);
        let result = async {
            let mut result = if self.options.on_transport.is_some() {
                Some(
                    self.call("live_subscribe", views::object(json!({"types":["selection","structure","transport"]})), signal.clone())
                        .await?,
                )
            } else {
                None
            };
            self.transport_events.set(result.as_ref().is_some_and(|r| r.is_error != Some(true)));
            if !self.transport_events.get() {
                result = Some(self.call("live_subscribe", views::object(json!({"types":["selection","structure"]})), signal).await?);
            }
            let heard = result.as_ref().is_some_and(|r| r.is_error != Some(true));
            if heard {
                if let Some(focus) = self.focus.borrow().as_ref() {
                    focus.slow();
                }
            }
            Ok::<_, RuntimeError>(heard)
        }
        .await;
        // Heard only once Live said yes. A refusal, or a call that failed, is asked again on the next turn.
        let heard = matches!(result, Ok(true));
        self.hearing.set(heard);
        if !heard {
            self.subscribed.set(false);
            self.transport_events.set(false);
        }
        self.spawn_transport();
    }
    fn spawn_transport(&self) {
        if let Some(this) = self.weak.upgrade() {
            // The transport clock reads Live on a timer, for the producer's view, not for a turn.
            tokio::task::spawn_local(kumi_ai::timing::background(async move {
                this.read_transport().await;
            }));
        }
    }
    /// Whether Live played at the last transport read Kumi made; None before the first.
    pub fn playing(&self) -> Option<bool> {
        match self.last_transport.borrow().split(':').next() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        }
    }
    /// What a transport read found: Live playing is heard, Kumi's own listens too (they play through Main).
    pub fn note_transport(&self, playing: bool) {
        self.note_heard(playing);
    }
    /// Whether Live is heard playing now, kept when that changes.
    fn note_heard(&self, playing: bool) {
        let mut heard = self.heard.borrow_mut();
        if heard.back().map(|(_, was)| *was) != Some(playing) {
            heard.push_back((self.now().timestamp_millis(), playing));
            while heard.len() > HEARD_KEPT {
                heard.pop_front();
            }
        }
    }
    /// The first time at or after `since` that Live was heard playing: at once when it was playing then.
    pub fn first_heard(&self, since: i64) -> Option<i64> {
        first_heard(&self.heard.borrow(), since)
    }
    fn report_transport(&self, transport: Option<LiveTransport>) {
        let key = transport
            .as_ref()
            .map(|t| {
                format!(
                    "{}:{}:{}:{}",
                    t.playing,
                    t.tempo.map(to_string).unwrap_or_else(|| "undefined".into()),
                    t.beats_per_bar.map(to_string).unwrap_or_else(|| "undefined".into()),
                    if t.playing { t.beat.map(to_string).unwrap_or_else(|| "undefined".into()) } else { String::new() }
                )
            })
            .unwrap_or_else(|| "null".into());
        if *self.last_transport.borrow() == key {
            return;
        }
        *self.last_transport.borrow_mut() = key;
        if let Some(callback) = &self.options.on_transport {
            let _ = catch_unwind(AssertUnwindSafe(|| callback(transport)));
        }
    }
    pub async fn read_transport(&self) {
        if self.options.on_transport.is_none() || self.closed.get() || !self.available.get() || self.lost.get() {
            return;
        }
        if self.transport_reading.replace(true) {
            self.transport_again.set(true);
            return;
        }
        Self::stop_timer(&self.transport_timer);
        let mut playing = self.last_transport.borrow().starts_with("true");
        let mut soon = false;
        let _ = async {
            if !self.has("live_discover") {
                soon = true;
                return Ok::<_, RuntimeError>(());
            }
            let signal = abort::any([self.lifetime.clone(), abort::timeout(3000)]);
            let count = self.transport_reads.get();
            self.transport_reads.set(count + 1);
            if count % 8 == 0 && self.has("live_song_state") {
                let song = self.call("live_song_state", JsonObject::new(), signal.clone()).await.ok();
                let state = match song.filter(|s| s.is_error != Some(true)) {
                    Some(song) => context::payload(&song)?,
                    None => JsonObject::new(),
                };
                let numerator = number(state.get("signatureNumerator"));
                let denominator = number(state.get("signatureDenominator"));
                if numerator > 0. && denominator > 0. {
                    self.bar_beats.set(Some(numerator * 4. / denominator));
                }
            }
            let sent = kumi_common::time::perf_now();
            let read = self
                .call("live_discover", views::object(json!({"kind":"set","fields":["tempo","position","playing"],"limit":1})), signal)
                .await?;
            let at = (sent + kumi_common::time::perf_now()) / 2.;
            let row = if read.is_error == Some(true) { None } else { views::rows(&context::payload(&read)?).first().cloned() };
            if let Some(row) = row.filter(|_| !self.closed.get()) {
                playing = row.get("playing") == Some(&Value::Bool(true));
                self.note_transport(playing);
                self.report_transport(Some(LiveTransport {
                    playing,
                    at,
                    tempo: row.get("tempo").and_then(Value::as_f64),
                    beat: row.get("position").and_then(Value::as_f64),
                    beats_per_bar: self.bar_beats.get().filter(|b| *b != 0. && !b.is_nan()),
                    meter: None,
                    line: None,
                }));
            }
            Ok(())
        }
        .await;
        self.transport_reading.set(false);
        if self.transport_again.replace(false) {
            self.spawn_transport();
        } else if !self.closed.get() && self.available.get() && !self.lost.get() && (soon || playing || !self.transport_events.get()) {
            let stop = Signal::new();
            *self.transport_timer.borrow_mut() = Some(stop.clone());
            let weak = self.weak.clone();
            let ms = if soon {
                500
            } else if playing {
                4000
            } else {
                2500
            };
            tokio::task::spawn_local(async move {
                tokio::select! {biased;_=stop.cancelled()=>{},_=sleep(Duration::from_millis(ms))=>{if let Some(this)=weak.upgrade(){this.spawn_transport();}}}
            });
        }
    }
    fn live_event(&self, event: JsonObject) {
        if event.get("type").and_then(Value::as_str) == Some("structure") {
            self.structure_events.set(self.structure_events.get() + 1);
        }
        if matches!(event.get("type").and_then(Value::as_str), Some("selection" | "structure")) {
            if let Some(focus) = self.focus.borrow().as_ref() {
                focus.poke();
            }
        }
        if event.get("type").and_then(Value::as_str) == Some("transport") {
            self.spawn_transport();
        }
        if event.get("type").and_then(Value::as_str) == Some("pointed") {
            if let (Some(callback), Some(pin)) = (&self.options.on_pointed, pointed_pin(&event)) {
                let _ = catch_unwind(AssertUnwindSafe(|| callback(pin)));
            }
        }
    }
    /// The model's bounded reads, with references authorized by this observation alone.
    pub async fn invoke(&self, name: &str, input: JsonObject, original: Signal) -> ToolResult {
        self.model_reads(name, vec![input], false, original).await
    }

    /// In a read script, independent discovery requests can reach the bridge on the same Live tick.
    /// No other operation is batched. All parents and cursors have to be current *before* the first read.
    pub(crate) async fn discover_many(&self, inputs: Vec<JsonObject>, original: Signal) -> ToolResult {
        self.model_reads("live_discover", inputs, true, original).await
    }

    async fn model_reads(&self, name: &str, inputs: Vec<JsonObject>, batch: bool, original: Signal) -> ToolResult {
        let signal = abort::any([original, self.lifetime.clone()]);
        let lease = self.lease.get();
        let mut reading = false;
        let result: Result<ToolResult, ReadError> = async {
            signal.check()?;
            if !self.available.get() || self.lost.get() || self.epoch.get().is_none() || self.tools().is_none() {
                return Err(observation(NO_CURRENT_LIVE));
            }
            let epoch = self.epoch.get().unwrap();
            self.ensure_catalog(signal.clone()).await?;
            self.assert_lease(lease, &signal)?;
            if !self.has(name) {
                return Err(observation("That read isn't available for the open Set right now"));
            }
            let mut queries = Vec::with_capacity(inputs.len());
            let structure = self.structure_events.get();
            let replacements = self.references.borrow().scheme.replacements;
            let mut seen = batch.then(BatchRows::default);
            for input in inputs {
                let named = self.references.borrow().lengthen(&Value::Object(input));
                let named = context::object(&named)?;
                let mut args = if name == "live_discover" { context::discovery_args(&named)? } else { named };
                let mut private_fields = Vec::new();
                if name == "live_discover" {
                    if matches!(args["kind"].as_str(), Some("session-clip" | "arrangement-clip")) {
                        if let Some(fields) = args.get_mut("fields").and_then(Value::as_array_mut) {
                            for extra in ["objectIdentity", "name"] {
                                if !fields.iter().any(|field| field == extra) {
                                    fields.push(json!(extra));
                                    private_fields.push(extra);
                                }
                            }
                        }
                    }
                    self.references.borrow().validate_parent_and_cursor(&args)?;
                } else {
                    self.references.borrow().require_fresh_references(&args)?;
                }
                queries.push((args, private_fields));
            }
            reading = true;
            if name != "live_discover" {
                self.guard_epoch(signal.clone(), epoch, lease).await?;
            }
            // Keep the same observation lease and the caller's exclusive hold until every reply is in.
            // Read the first pages together, then process in input order so short names are deterministic.
            // Only a whole, checked group gets back to the script. Never register a late reply after a failure.
            let mut answers = Vec::new();
            let mut pending = queries.as_slice();
            while !pending.is_empty() {
                let width = if batch { discovery_group_len(pending) } else { 1 };
                let (group, rest) = pending.split_at(width);
                pending = rest;
                self.assert_lease(lease, &signal)?;
                let results = futures::future::join_all(group.iter().map(|(args, _)| {
                    self.call(name, args.clone(), signal.clone()).map(|result| {
                        let page = result?;
                        if result_size(&page) > 64 * 1024 {
                            return Err(observation("Result too large; narrow fields/parent/page instead of requesting a whole Set dump."));
                        }
                        Ok(page)
                    })
                }))
                .await;
                self.assert_lease(lease, &signal)?;
                let mut pages = Vec::with_capacity(group.len());
                for ((args, private_fields), result) in group.iter().zip(results) {
                    let mut result = result?;
                    if result.is_error != Some(true) && name == "live_discover" {
                        result = self.discovery_pages(result, args, private_fields, epoch, lease, &signal, seen.as_mut()).await?;
                        // A later page can invalidate the observation even when the first is still usable
                        // as a partial page. Never register the next reply against the new observation.
                        if batch {
                            self.assert_lease(lease, &signal)?;
                        }
                    }
                    pages.push(result);
                }
                // Each discovery page carries its epoch. Verify Live is still connected on that epoch
                // after the whole group, as for a single discovery after all its pages.
                self.guard_epoch(signal.clone(), epoch, lease).await?;
                if batch && (self.structure_events.get() != structure || self.references.borrow().scheme.replacements != replacements) {
                    return Err(observation("Live's structure changed during these reads. Refresh and read again."));
                }
                for result in pages {
                    if result.is_error != Some(true) {
                        if name == "live_snapshot" {
                            let data = context::payload(&result)?;
                            self.assert_epoch(data.get("epoch"), epoch)?;
                            let snapshot = context::object(data.get("snapshot").unwrap_or(&Value::Null))?;
                            if Some(context::set_identity(&context::object(snapshot.get("set").unwrap_or(&Value::Null))?)?)
                                != *self.set.borrow()
                            {
                                return Err(self.changed());
                            }
                        } else if name == "live_status" {
                            let data = context::status_payload(&result)?;
                            if data.get("connected") != Some(&Value::Bool(true)) {
                                self.lose_live();
                            }
                            self.assert_epoch(data.get("epoch"), epoch)?;
                        }
                    }
                    let encoded =
                        self.references.borrow_mut().encode(&result, epoch, name == "live_discover", &self.iso_now(), &self.generation);
                    if encoded.is_error {
                        self.discard_reads();
                        return Ok(encoded);
                    }
                    if !batch {
                        return Ok(encoded);
                    }
                    answers.push(encoded.text);
                }
            }
            Ok(ToolResult::text(format!("[{}]", answers.join(","))))
        }
        .await;
        match result {
            Ok(result) => result,
            Err(error) => {
                if reading && lease == self.lease.get() {
                    self.discard_reads();
                }
                ToolResult::error(match error {
                    ReadError::Observation(error) => error.0,
                    ReadError::Other(_) => "Live read failed; refresh current observations and narrow the request before retrying.".into(),
                })
            }
        }
    }

    async fn discovery_pages(
        &self,
        mut result: CallToolResult,
        args: &JsonObject,
        private_fields: &[&str],
        epoch: f64,
        lease: u64,
        signal: &Signal,
        seen: Option<&mut BatchRows>,
    ) -> Result<CallToolResult, ReadError> {
        self.assert_epoch(context::payload(&result)?.get("epoch"), epoch)?;
        let kind = args["kind"].as_str().unwrap();
        let first = context::discovery_payload(&result, kind, epoch)?;
        let mut items = views::rows(&first);
        if kind == "set" && (items.len() != 1 || Some(context::set_identity(&context::object(&items[0])?)?) != *self.set.borrow()) {
            return Err(self.changed());
        }
        let mut next = next_cursor(&first);
        self.register_rows(kind, &object_rows(&items)?, args, next.as_deref())?;
        let mut pages = 1;
        while next.is_some() && pages < 3 && stringify(&json!(items)).len() < 32 * 1024 {
            let mut page_args = args.clone();
            page_args.insert("cursor".into(), json!(next));
            let more = self.call("live_discover", page_args.clone(), signal.clone()).await?;
            self.assert_lease(lease, signal)?;
            if more.is_error == Some(true) || result_size(&more) > 64 * 1024 {
                break;
            }
            let page = (|| -> Result<JsonObject, ReadError> {
                self.assert_epoch(context::payload(&more)?.get("epoch"), epoch)?;
                let page = context::discovery_payload(&more, kind, epoch)?;
                self.register_rows(kind, &object_rows(&views::rows(&page))?, &page_args, next_cursor(&page).as_deref())?;
                Ok(page)
            })();
            let page = match page {
                Ok(page) => page,
                // Registration can reject a later row after registering earlier ones. A group
                // must not keep those refs and present a successful partial result.
                Err(error) if seen.is_some() => return Err(error),
                Err(_) => break,
            };
            items.extend(views::rows(&page));
            next = next_cursor(&page);
            pages += 1;
        }
        if let Some(seen) = seen {
            seen.check(&items)?;
        }
        if pages > 1 || !private_fields.is_empty() {
            let mut merged = context::payload(&result)?;
            for row in items.iter_mut().filter_map(Value::as_object_mut) {
                for field in private_fields {
                    row.shift_remove(*field);
                }
            }
            merged.insert("items".into(), json!(items));
            if pages > 1 {
                merged.shift_remove("nextCursor");
                merged.insert("truncated".into(), json!(next.is_some()));
                if let Some(next) = next {
                    merged.insert("nextCursor".into(), json!(next));
                }
            }
            result = views::wrapped(merged);
        }
        Ok(result)
    }
    pub async fn rows(&self, kind: &str, extra: JsonObject, signal: Signal) -> Result<Vec<JsonObject>, ReadError> {
        self.read_rows(kind, extra, signal, false).await
    }
    /// A partial list can be shown, but can't establish that a stretch of the Arrangement is empty.
    pub(crate) async fn read_rows(
        &self,
        kind: &str,
        extra: JsonObject,
        signal: Signal,
        require_complete: bool,
    ) -> Result<Vec<JsonObject>, ReadError> {
        if !self.available.get() || self.lost.get() || self.epoch.get().is_none() || self.tools().is_none() {
            return Err(observation(NO_CURRENT_LIVE));
        }
        let epoch = self.epoch.get().unwrap();
        let mut input = views::object(json!({"kind":kind,"limit":self.page_limit(),"budget":self.whole_budget()}));
        input.extend(context::object(&self.references.borrow().lengthen(&Value::Object(extra)))?);
        let args = context::discovery_args(&input)?;
        let read = views::pages(self, args.clone(), abort::any([signal, self.lifetime.clone()])).await?;
        if read.is_error == Some(true) {
            use kumi_agent::mcp::types::ContentBlock;
            let text = read
                .content
                .iter()
                .filter_map(|b| if let ContentBlock::Text { text, .. } = b { Some(text.as_str()) } else { None })
                .collect::<String>();
            return Err(observation(if text.is_empty() { "Live read failed" } else { &text }));
        }
        let page = context::discovery_payload(&read, kind, epoch)?;
        if require_complete && (page["truncated"] != false || next_cursor(&page).is_some()) {
            return Err(observation("Live returned only part of the requested list."));
        }
        self.register_rows(kind, &object_rows(&views::rows(&page))?, &args, next_cursor(&page).as_deref())?;
        let slim = super::references::slim_mixers(&views::object(json!({"items":page["items"]})));
        let shown = self.references.borrow_mut().shorten(&Value::Object(slim));
        Ok(object_rows(shown["items"].as_array().unwrap())?)
    }
}
#[async_trait(?Send)]
impl ViewHost for LiveConnection {
    fn available(&self) -> bool {
        self.available.get() && !self.lost.get()
    }
    fn has(&self, name: &str) -> bool {
        self.tools().is_some_and(|t| t.has(name))
    }
    fn version(&self) -> Option<String> {
        self.endpoint.borrow().as_ref().and_then(|e| e.server_info()).map(|s| s.version)
    }
    async fn call(&self, name: &str, args: JsonObject, signal: Signal) -> Result<CallToolResult, RuntimeError> {
        let tools = self.tools().ok_or_else(|| RuntimeError::plain(NO_CURRENT_LIVE))?;
        if name == "live_run_python" {
            return self.python(&tools, args, signal).await;
        }
        tools.call(name, args, signal, CallOptions { host: true }).await
    }
}
impl LiveConnection {
    /// Python run in Live, with the places it names that a restructure moved read again first (`References::moved`).
    /// Python gets Live's objects by ref string from Live's registry, with no read of the place as the bridge's
    /// changes have, so a ref a restructure moved would name what used to be at its new place. Kumi's own scripts
    /// read them again first thing in the same run; other code (run_python's, or a script given a `ref`, which Live
    /// gets before the code runs) has a run of its own first, which changes nothing.
    async fn python(&self, tools: &AllowedTools, mut args: JsonObject, signal: Signal) -> Result<CallToolResult, RuntimeError> {
        let code = args.get("code").and_then(Value::as_str).unwrap_or_default().to_owned();
        let named = args.get("ref").and_then(Value::as_str).unwrap_or_default().to_owned();
        let places = self.references.borrow().moved_places(&[&code, &named]);
        if places.is_empty() {
            return tools.call("live_run_python", args, signal, CallOptions { host: true }).await;
        }
        let again = format!("PLACES = {}\n{}", stringify(&json!(places)), MOVED_PLACES);
        let ran = |result: &CallToolResult| {
            result.is_error != Some(true) && context::payload(result).is_ok_and(|body| body.get("ok") == Some(&json!(true)))
        };
        let inline = code.starts_with("# kumi:")
            && args.get("mode").and_then(Value::as_str) != Some("eval")
            && self.references.borrow().moved_places(&[&named]).is_empty()
            && code.len() + again.len() < 65_000;
        if inline {
            let (first, rest) = code.split_once('\n').unwrap_or((&code, ""));
            args.insert("code".into(), json!(format!("{first}\n{again}{rest}")));
            let result = tools.call("live_run_python", args, signal, CallOptions { host: true }).await?;
            if ran(&result) {
                self.references.borrow_mut().read_again(&places);
            }
            return Ok(result);
        }
        let first = tools
            .call(
                "live_run_python",
                context::object(&json!({"code":format!("# kumi:moved-places\n{again}"),"mode":"exec","timeoutMs":10000}))?,
                signal.clone(),
                CallOptions { host: true },
            )
            .await?;
        if !ran(&first) {
            return Ok(first);
        }
        self.references.borrow_mut().read_again(&places);
        tools.call("live_run_python", args, signal, CallOptions { host: true }).await
    }
}
/// Has Live read again the places a Python run names, before the run (`LiveConnection::python`).
const MOVED_PLACES: &str = include_str!("assets/moved-places.py");
fn result_size(result: &CallToolResult) -> usize {
    stringify(&serde_json::to_value(result).unwrap()).len()
}
fn next_cursor(body: &JsonObject) -> Option<String> {
    body.get("nextCursor").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}
fn object_rows(rows: &[Value]) -> Result<Vec<JsonObject>, ObservationError> {
    rows.iter().map(context::object).collect()
}
fn number(value: Option<&Value>) -> f64 {
    match value {
        None => f64::NAN,
        Some(Value::Null) => 0.,
        Some(Value::Bool(v)) => {
            if *v {
                1.
            } else {
                0.
            }
        }
        Some(Value::Number(v)) => v.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(v)) => kumi_common::js::number::parse(v).unwrap_or(f64::NAN),
        Some(Value::Array(v)) => {
            fn array_text(v: &Value) -> String {
                match v {
                    Value::Null => String::new(),
                    Value::Array(a) => a.iter().map(array_text).collect::<Vec<_>>().join(","),
                    Value::Object(_) => "[object Object]".into(),
                    Value::String(s) => s.clone(),
                    v => stringify(v),
                }
            }
            kumi_common::js::number::parse(&v.iter().map(array_text).collect::<Vec<_>>().join(",")).unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_heard_when_live_plays_after_it_or_was_playing_then() {
        let heard = VecDeque::from([(1_000, true), (5_000, false), (9_000, true), (12_000, false)]);
        // Made while it played: heard at once.
        assert_eq!(first_heard(&heard, 2_000), Some(2_000));
        // Made while stopped: heard when it played next.
        assert_eq!(first_heard(&heard, 6_000), Some(9_000));
        // Never played since.
        assert_eq!(first_heard(&heard, 13_000), None);
        // Before anything was read.
        assert_eq!(first_heard(&heard, 500), Some(1_000));
        assert_eq!(first_heard(&VecDeque::new(), 500), None);
    }
}
