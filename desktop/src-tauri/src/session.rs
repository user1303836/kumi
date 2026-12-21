//! One trusted webview. The reader must keep draining Kumi while an answer is in flight.
use kumi::desktop::{self, DawId, DeviceHost, Op, Reply, Session, Snapshot, Target, Update};
use kumi_agent::core::export::Format;
use kumi_listening::slots::Said;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tauri::{ipc::Channel, State};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};

type Response = Result<Value, String>;
type Return = oneshot::Sender<Response>;
const CLOSED: &str = "This session has closed.";
#[derive(Default)]
pub struct Studio(AsyncMutex<Option<Run>>, AtomicU64);
struct Run {
    generation: u64,
    requests: mpsc::Sender<Request>,
    end: oneshot::Sender<()>,
    done: oneshot::Receiver<Result<(), String>>,
    host: Arc<Host>,
    media: Arc<Media>,
}
enum Request {
    Post(Op, oneshot::Sender<Result<Reply, String>>),
    Watch(Option<u32>, Return),
}

#[derive(Default)]
pub struct Media {
    map: Mutex<Option<Arc<kumi::map::Page>>>,
    files: Mutex<HashMap<String, bool>>,
    made: Mutex<HashSet<String>>,
}
impl Media {
    fn palette(&self, view: Option<&kumi_agent::core::palette::PaletteView>) {
        let mut files = self.files.lock().unwrap();
        files.clear();
        if let Some(p) = view {
            files.extend(p.files.iter().map(|f| (f.path.clone(), !f.song)))
        }
    }
    pub fn remember_made(&self, path: String) {
        self.made.lock().unwrap().insert(path);
    }
    pub fn design_source(&self, path: &str) -> bool {
        self.files.lock().unwrap().get(path) == Some(&true)
    }
    pub fn page(&self) -> Result<Arc<kumi::map::Page>, String> {
        self.map.lock().unwrap().clone().ok_or_else(|| "Reopen the sound map.".into())
    }
    pub fn audio(&self, id: Option<String>, path: Option<String>) -> Result<(String, f64, f64), String> {
        if let Some(id) = id {
            let page = self.page()?;
            let (_, p) = page.point(&id).ok_or("Choose a sound on the map.")?;
            Ok((p.path.clone(), p.from as f64, p.seconds as f64))
        } else if let Some(path) = path.filter(|p| self.files.lock().unwrap().contains_key(p) || self.made.lock().unwrap().contains(p)) {
            Ok((path, 0., 30.))
        } else {
            Err("Choose a file in the current palette.".into())
        }
    }
}

struct Host {
    updates: Channel<Value>,
    pending: Mutex<HashMap<u64, (bool, Return)>>,
}

// Dropping a cancelled tool future withdraws any request the UI has not claimed yet.
struct Pending<'a>(&'a Host, u64);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap().remove(&self.1);
    }
}

#[async_trait::async_trait]
impl DeviceHost for Host {
    fn description(&self) -> String {
        "Chord Workshop edits the progression, notes, key, scale, rhythm and voicings. For chord requests, use it instead of writing a DAW clip unless the producer asks for a project change. Call describe for argument shapes. Never assume a track is monitoring MIDI.".into()
    }
    fn context(&self, project: Value) {
        let _ = self.updates.send(json!({"kind":"project","project":project}));
    }
    async fn invoke(&self, request: Value) -> Response {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, (false, tx));
        let _guard = Pending(self, id);
        self.updates.send(json!({"kind":"device","id":id,"request":request})).map_err(|_| CLOSED.to_string())?;
        rx.await.map_err(|_| CLOSED.to_string())?
    }
}

impl Studio {
    pub fn page(&self) -> u64 {
        self.1.load(Ordering::Acquire)
    }
    pub async fn close(&self, page: Option<u64>) -> Result<(), String> {
        let mut guard = self.0.lock().await;
        if page.is_some_and(|stamp| self.page() != stamp) {
            return Ok(());
        }
        if let Some(run) = guard.take() {
            return run.close().await;
        }
        Ok(())
    }
    pub async fn media(&self, generation: u64) -> Result<Arc<Media>, String> {
        self.0.lock().await.as_ref().filter(|r| r.generation == generation).map(|r| r.media.clone()).ok_or_else(|| CLOSED.into())
    }
}
impl Run {
    async fn close(self) -> Result<(), String> {
        self.host.pending.lock().unwrap().clear();
        let _ = self.end.send(());
        self.done.await.map_err(|_| CLOSED.to_string())?
    }
}

#[tauri::command]
pub async fn device_claim(studio: State<'_, Studio>, id: u64) -> Result<(), String> {
    let current = studio.0.lock().await;
    let host = &current.as_ref().ok_or(CLOSED)?.host;
    let mut queue = host.pending.lock().unwrap();
    let (claimed, _) = queue.get_mut(&id).ok_or("This edit was cancelled.")?;
    if *claimed {
        return Err("Already handled.".into());
    }
    *claimed = true;
    Ok(())
}

#[tauri::command]
pub async fn device_reply(studio: State<'_, Studio>, id: u64, value: Option<Value>, error: Option<String>) -> Result<(), String> {
    if let Some(run) = studio.0.lock().await.as_ref() {
        if let Some((true, tx)) = run.host.pending.lock().unwrap().remove(&id) {
            let _ = tx.send(match error {
                Some(message) => Err(message),
                None => Ok(value.unwrap_or(Value::Null)),
            });
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn disconnect(studio: State<'_, Studio>) -> Result<(), String> {
    studio.close(None).await
}

#[tauri::command]
pub async fn connect(studio: State<'_, Studio>, daw: String, updates: Channel<Value>, generation: u64) -> Result<(), String> {
    let target = match daw.as_str() {
        "chat" => Target::Chat,
        "live" => Target::Daw(DawId::Ableton),
        "reaper" => Target::Daw(DawId::Reaper),
        "renoise" => Target::Daw(DawId::Renoise),
        _ => return Err("Choose a supported DAW.".into()),
    };
    studio.1.fetch_add(1, Ordering::AcqRel);
    let mut active = studio.0.lock().await;
    if let Some(run) = active.take() {
        run.close().await?;
    }
    let host = Arc::new(Host { updates: updates.clone(), pending: Mutex::default() });
    let session = desktop::open_with_device(target, desktop::process_env(), host.clone()).map_err(|e| e.message().to_string())?;
    let (requests, rx) = mpsc::channel(80);
    let (end, closing) = oneshot::channel();
    let (finish, done) = oneshot::channel();
    let media = Arc::<Media>::default();
    *active = Some(Run { requests, end, done, generation, host, media: media.clone() });
    tauri::async_runtime::spawn(async move {
        let result = pump(session, rx, closing, updates, media).await;
        let _ = finish.send(result);
    });
    Ok(())
}

fn snapshot(s: Snapshot) -> Value {
    json!({"status":s.status,"library":s.library,"jobs":s.jobs,"canBackground":s.can_background,
        "shows":s.shows,"windows":s.windows,"answeringFallback":s.answering_fallback,
        "models":s.models.map(|m|json!({"current":m.current,"fast":m.fast,"fallback":m.fallback,"servers":m.servers}))})
}

async fn pump(
    mut session: Session,
    mut commands: mpsc::Receiver<Request>,
    mut closing: oneshot::Receiver<()>,
    out: Channel<Value>,
    media: Arc<Media>,
) -> Result<(), String> {
    let mut pending = HashMap::new();
    let mut start = None;
    let mut stopped = false;
    loop {
        tokio::select! {
            _=&mut closing, if !stopped => {session.close(); stopped=true;}
            request=commands.recv(), if !stopped => match request{
                Some(Request::Post(op,respond))=>match session.post(op){
                    Ok(id)=>{pending.insert(id,respond);}
                    Err(e)=>{let _=respond.send(Err(e.message().into()));}
                },
                Some(Request::Watch(id,respond))=>{let _=respond.send(session.watch_job(id).map(|()|Value::Null).map_err(|e|e.message().into()));}
                None=>{session.close();stopped=true;}
            },
            update=session.recv()=> {
                let payload=match update{
                    Some(Update::Hello{capabilities,snapshot:s})=>{
                        if stopped {continue;}
                        match session.post(desktop::op::Start{}){
                            Ok(id)=>start=Some(id),
                            Err(e)=>{let _=out.send(json!({"kind":"fatal","message":e.message()}));session.close();stopped=true;continue;}
                        }
                        json!({"kind":"hello","capabilities":capabilities,"snapshot":snapshot(s)})
                    }
                    Some(Update::Snapshot(s))=>json!({"kind":"snapshot","snapshot":snapshot(s)}),
                    Some(Update::Event(kumi_agent::core::contracts::SessionEvent::Palette{palette}))=>{
                        media.palette(palette.as_ref());
                        json!({"kind":"event","event":{"type":"palette"}})
                    }
                    Some(Update::Event(event))=>json!({"kind":"event","event":event}),
                    Some(Update::Job(job))=>json!({"kind":"job","job":job}),
                    Some(Update::Reply{id,reply})=>{
                        if Some(id)==start{
                            start=None;
                            json!({"kind":"ready","error":reply.err().map(|e|e.message().to_string())})
                        }else{
                            if let Ok(Reply::Palette(view))=&reply {media.palette(view.as_ref())}
                            if let Some(tx)=pending.remove(&id){let _=tx.send(reply.map_err(|e|e.message().into()));}
                            continue;
                        }
                    }
                    Some(Update::Fatal(message))=>{let _=out.send(json!({"kind":"fatal","message":message}));return if stopped{Err(message)}else{Ok(())};}
                    Some(Update::Ended{drained})=>{let _=out.send(json!({"kind":"ended","drained":drained}));return if drained{Ok(())}else{Err("Kumi could not finish saving the previous session. Check its history before continuing.".into())};}
                    None=>return Err(CLOSED.into()),
                };
                if !stopped && out.send(payload).is_err(){session.close();stopped=true;}
            }
        }
    }
}

#[tauri::command]
pub async fn session_op(studio: State<'_, Studio>, generation: u64, mut request: Value) -> Response {
    let (queue, media) = {
        let active = studio.0.lock().await;
        let r = active.as_ref().filter(|r| r.generation == generation).ok_or(CLOSED)?;
        (r.requests.clone(), r.media.clone())
    };
    let kind = request["type"].as_str().unwrap_or_default();
    match kind {
        "changelog" => {
            let news = kumi::whats_new::changelog(kumi::KUMI_VERSION, None).ok_or("No changes found.")?;
            return Ok(json!({"title":news.title,"items":news.items,"more":news.more,"link":kumi::whats_new::history_link()}));
        }
        "watch-job" => {
            let id = serde_json::from_value(request["id"].clone()).map_err(|e| e.to_string())?;
            let (tx, rx) = oneshot::channel();
            queue.try_send(Request::Watch(id, tx)).map_err(|e| e.to_string())?;
            return rx.await.map_err(|_| CLOSED.to_string())?;
        }
        "map-ask" | "map-gather" | "map-near" => {
            let page = media.page()?;
            let ids: Vec<String> = serde_json::from_value(request["ids"].clone()).map_err(|e| e.to_string())?;
            if ids.len() > 10_000 {
                return Err("Select at most 10,000 items.".into());
            }
            if kind == "map-ask" {
                return page
                    .asked(request["action"].as_str().unwrap_or_default(), &ids)
                    .map(Value::String)
                    .ok_or_else(|| "Choose points on this map.".into());
            }
            request = if kind == "map-near" {
                let paths: Vec<_> = ids.iter().filter_map(|id| page.point(id).map(|(_, p)| &p.path)).collect();
                json!({"type":"map-near","paths":paths,"limit":request["limit"].as_u64().unwrap_or(12).min(200)})
            } else {
                json!({"type":"palette-gather","files":page.gathered(&ids)})
            };
        }
        "start" | "close" => return Err("Use the connection controls.".into()),
        _ => {}
    }
    let format = match request["format"].as_str() {
        Some("html") => Format::Html,
        Some("json") => Format::Json,
        _ => Format::Markdown,
    };
    let op: Op = serde_json::from_value(request).map_err(|e| e.to_string())?;
    let (tx, rx) = oneshot::channel();
    queue.try_send(Request::Post(op, tx)).map_err(|e| e.to_string())?;
    let result = rx.await.map_err(|_| CLOSED.to_string())??;
    project(result, &media, format).await
}

// Reply contains internal structures, some with credentials and checkpoints. Project only what's displayed.
async fn project(reply: Reply, media: &Media, format: Format) -> Response {
    use Reply::*;
    macro_rules! values {
        ($r:expr; $($v:ident),*)=>{match $r { $($v(x)=>Ok(json!(x)),)* _=>Ok(Value::Null) }};
    }
    match reply {
        Map(data) => {
            let page = Arc::new(kumi::map::Page::new(data).with_palette());
            *media.map.lock().unwrap() = Some(page.clone());
            tauri::async_runtime::spawn_blocking(move || Value::String(page.points())).await.map_err(|e| e.to_string())
        }
        Palette(view) => Ok(json!(view)),
        Music(m) => Ok(
            json!({"status":m.status,"agreed":m.agreed,"held":m.held,"found":m.found.map(|f|json!({"folder":f.folder,"songs":f.songs,"capped":f.capped,"cloud":f.cloud}))}),
        ),
        Remembered(m) => Ok(json!(m.map(|x| json!({"settings":x.settings,"devices":x.devices,"started":x.started,"won":x.won})))),
        Slots(s) => match s {
            Said::Slots { lines, footer } => Ok(json!({"lines":lines,"footer":footer})),
            Said::Done(text) => Ok(json!({"lines":[text]})),
            Said::Refused(why) => Err(why),
        },
        FindConversation(found) => {
            use kumi_agent::core::contracts::ConversationMatch;
            match found {
                ConversationMatch::One(row) => Ok(json!({"row": row})),
                ConversationMatch::Several(rows) => Ok(json!({"rows":rows})),
                ConversationMatch::Gone => Err("That conversation is no longer kept.".into()),
                ConversationMatch::None => Err("No matching conversation.".into()),
            }
        }
        ConversationToExport(found) => tauri::async_runtime::spawn_blocking(move || {
            let env = desktop::process_env();
            let redactor = tokio::runtime::Handle::current().block_on(kumi::export::redactor_for(&env));
            let result = kumi::export::exported(found, format, &redactor)?;
            Ok(json!({"name":result.name,"text":result.text}))
        })
        .await
        .map_err(|e| e.to_string())?,
        FocusBody(Some(body)) => Ok(match body {
            kumi_agent::core::view::FocusBody::Tree(x) => json!(x),
            kumi_agent::core::view::FocusBody::Notes(x) => json!(x),
            kumi_agent::core::view::FocusBody::Grid(x) => json!(x),
            kumi_agent::core::view::FocusBody::Timeline(x) => json!(x),
            kumi_agent::core::view::FocusBody::Tracker(x) => json!(x),
            kumi_agent::core::view::FocusBody::Matrix(x) => json!(x),
            kumi_agent::core::view::FocusBody::Keyzones(x) => json!(x),
            kumi_agent::core::view::FocusBody::Routing(x) => json!(x),
            kumi_agent::core::view::FocusBody::Mixer(x) => json!(x),
            _ => Value::Null,
        }),
        LearnMusic(r) | SetMusicFolders(r) => r.map(|_| Value::Null),
        ForgetMusic(r) => r.map(|_| Value::Null),
        RunJobAgain(r) => r.map(|id| json!(id)),
        MapNear(r) => {
            let paths = r?;
            let page = media.page()?;
            let mut wanted: HashSet<_> = paths.iter().map(String::as_str).collect();
            let mut found = HashMap::new();
            for (i, path) in page.sound_paths().enumerate() {
                if wanted.is_empty() {
                    break;
                }
                if wanted.remove(path) {
                    found.insert(path, format!("sounds:{i}"));
                }
            }
            Ok(json!(paths.iter().filter_map(|path| found.get(path.as_str())).collect::<Vec<_>>()))
        }
        other => values!(other;References,Steer,Aside,Undo,TakeBackPlan,TakeBack,Conversations,AllConversations,
            ResumeConversation,RenameConversation,PinConversation,DeleteConversation,ForkConversation,ConversationNow,
            ConversationLines,Memory,Taste,ForgetTaste,Forget,ChangeNote,Recipes,RunRecipe,ForgetRecipe,Techniques,
            ForgetTechnique,AnswerTechnique,Lessons,ForgetLesson,StopGoal,StopLoop,StopDaw,DawRecording,StopJob,
            Background,CarryOn,PaletteGather,PaletteRemove,PaletteCommand,PaletteNames,MusicFolders,MapKey,
            AudioStatus,Providers,LocalModels,ChooseDefault,Models,ChooseModel,SetFast,SaveKey,SignOut,MissingModel),
    }
}
