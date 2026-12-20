use async_trait::async_trait;
use futures::FutureExt;
use kumi::models::*;
use kumi_ai::{
    auth::store::{open_credential_store, Credential, CredentialStore},
    error::LanguageModelError,
    http::{default_fetch, Fetch, FetchInit, Response},
    providers::{
        catalog::{self, Catalog},
        models::ApiKeyCheck,
        table::{add_test_rows, ProviderRow, API_KEY_ROW},
        Effort, ProviderId,
    },
};
use kumi_types::{errors::FailureKind, system::Env};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
const GOOD: &str = "sk-ant-fixture-good-0001";
struct Anthropic;
#[async_trait(?Send)]
impl Fetch for Anthropic {
    async fn fetch(&self, url: &str, init: FetchInit) -> Result<Response, LanguageModelError> {
        tokio::task::yield_now().await;
        if url != "https://api.anthropic.com/v1/models?limit=100" {
            return Ok(Response::text_response(404, ""));
        }
        if init.headers.get("x-api-key").map(String::as_str) != Some(GOOD) {
            return Ok(Response::json_response(401, json!({"error":{"message":"invalid x-api-key"}})));
        }
        Ok(Response::json_response(
            200,
            json!({"data":[{"id":"claude-sonnet-5-5","display_name":"Claude Sonnet 5.5","capabilities":{"effort":{"supported":true,"low":{"supported":true},"medium":{"supported":true},"high":{"supported":true},"xhigh":{"supported":true},"max":{"supported":true}}}},{"id":"claude-haiku-4-5","display_name":"Claude Haiku 4.5","capabilities":{"effort":{"supported":false}}}]}),
        ))
    }
}
struct Offline;
#[async_trait(?Send)]
impl Fetch for Offline {
    async fn fetch(&self, _: &str, _: FetchInit) -> Result<Response, LanguageModelError> {
        Err(LanguageModelError::other("offline"))
    }
}
/// ChatGPT's model list: Astra offers a faster tier, Luna none; GPT-5.5 hidden, as ChatGPT hides a model it's retiring.
struct Chatgpt;
#[async_trait(?Send)]
impl Fetch for Chatgpt {
    async fn fetch(&self, url: &str, _: FetchInit) -> Result<Response, LanguageModelError> {
        if !url.starts_with("https://chatgpt.com/backend-api/codex/models") {
            return Ok(Response::text_response(404, ""));
        }
        Ok(Response::json_response(
            200,
            json!({"models":[
                {"slug":"gpt-6-astra","display_name":"GPT-6 Astra","priority":1,"visibility":"list","service_tiers":[{"id":"priority","name":"Fast","description":"2x speed, increased usage"}]},
                {"slug":"gpt-6-luna","display_name":"GPT-6 Luna","priority":2,"visibility":"list","service_tiers":[]},
                {"slug":"gpt-5.5","display_name":"GPT-5.5","priority":13,"visibility":"hide","service_tiers":[]}
            ]}),
        ))
    }
}
struct Fixture {
    _folder: tempfile::TempDir,
    control: ModelControl,
    store: Rc<dyn CredentialStore>,
    settings_file: String,
    changes: Rc<Cell<usize>>,
}
impl Fixture {
    fn new(env: Env) -> Self {
        Self::with_fetch(env, Rc::new(Anthropic))
    }
    fn with_fetch(env: Env, fetch: Rc<dyn Fetch>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store: Rc<dyn CredentialStore> = Rc::new(open_credential_store(folder.path().join("auth.json")));
        let settings_file = folder.path().join("settings.json").to_string_lossy().into_owned();
        let changes = Rc::new(Cell::new(0));
        let control = create_model_control(ModelControlOptions {
            store: store.clone(),
            settings_file: settings_file.clone(),
            env,
            fetch: Some(fetch),
            changed: Rc::new({
                let changes = changes.clone();
                move || {
                    changes.set(changes.get() + 1);
                    async { Ok(()) }.boxed_local()
                }
            }),
            say: None,
            installed: Some(Rc::new(|_| false)),
            lists: None,
        });
        Self { _folder: folder, control, store, settings_file, changes }
    }
    fn settings(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(&self.settings_file).unwrap()).unwrap()
    }
}
#[tokio::test(flavor = "current_thread")]
async fn keys_are_kept_only_when_the_provider_accepts_them_then_models_are_available() {
    let f = Fixture::new(Env::new());
    assert!(!f.control.providers().await.unwrap().iter().find(|p| p.id == ProviderId::parse("anthropic").unwrap()).unwrap().signed_in);
    let error = f.control.choose("anthropic/claude-sonnet-5-5").await.unwrap_err();
    assert_eq!(error.kumi().unwrap().kind, FailureKind::Auth);
    assert_eq!(error.kumi().unwrap().provider.as_deref(), Some("anthropic"));
    assert_eq!(
        f.control.save_key(ProviderId::parse("anthropic").unwrap(), "sk-ant-fixture-bad-0002", None).await.unwrap(),
        ApiKeyCheck::Refused
    );
    assert!(f.store.get("anthropic").await.unwrap().is_none());
    assert_eq!(f.control.save_key(ProviderId::parse("anthropic").unwrap(), &format!(" {GOOD}\n"), None).await.unwrap(), ApiKeyCheck::Ok);
    assert_eq!(f.store.get("anthropic").await.unwrap(), Some(Credential::ApiKey { key: GOOD.into() }));
    assert_eq!(
        f.control.providers().await.unwrap().iter().find(|p| p.id == ProviderId::parse("anthropic").unwrap()).unwrap().via.as_deref(),
        Some("saved key")
    );
    assert_eq!(
        f.control.models("anthropic", false).await.unwrap().iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["Claude Sonnet 5.5", "Claude Haiku 4.5"]
    );
}
#[tokio::test(flavor = "current_thread")]
async fn model_and_effort_persist_an_unsupported_effort_reverts_and_signout_is_applied() {
    let f = Fixture::new(Env::new());
    f.control.save_key(ProviderId::parse("anthropic").unwrap(), GOOD, None).await.unwrap();
    assert_eq!(f.control.choose_default().await.unwrap().unwrap().model.id, "anthropic/claude-sonnet-5-5");
    f.control.set_effort(Some(Effort::Max)).await.unwrap();
    assert_eq!(f.settings(), json!({"model":"anthropic/claude-sonnet-5-5","effort":"max"}));
    let mut current = serde_json::to_value(f.control.current()).unwrap();
    current["efforts"] = json!(current["efforts"].as_array().unwrap().len());
    assert_eq!(
        current,
        json!({"model":"anthropic/claude-sonnet-5-5","provider":"anthropic","name":"Claude Sonnet 5.5","effort":"max","efforts":5,"pinned":false})
    );
    let binding = f.control.binding().await.unwrap();
    assert_eq!(binding.id, "anthropic/claude-sonnet-5-5");
    assert!(Rc::ptr_eq(&binding.model, &f.control.binding().await.unwrap().model));
    f.control.choose("anthropic/claude-haiku-4-5").await.unwrap();
    assert_eq!(f.settings(), json!({"model":"anthropic/claude-haiku-4-5"}));
    let before = f.changes.get();
    assert!(f.control.set_effort(Some(Effort::Max)).await.is_err());
    assert_eq!(f.changes.get(), before);
    assert_eq!(f.settings(), json!({"model":"anthropic/claude-haiku-4-5"}));
    assert!(f.changes.get() >= 3);
    assert!(f.control.sign_out(ProviderId::parse("anthropic").unwrap()).await.unwrap());
    let error = f.control.binding().await.err().unwrap();
    assert_eq!(error.kumi().unwrap().kind, FailureKind::Auth);
    assert_eq!(error.kumi().unwrap().provider.as_deref(), Some("anthropic"));
    assert!(!f.control.sign_out(ProviderId::parse("anthropic").unwrap()).await.unwrap());
}
/// Signed in to ChatGPT, with a token good for a day.
async fn sign_in_chatgpt(store: &Rc<dyn CredentialStore>) {
    use base64::Engine;
    let claims = json!({"https://api.openai.com/auth":{"chatgpt_account_id":"acct-1"},"exp":kumi_common::time::now_ms()/1000+3600});
    let access = format!("e30.{}.sig", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap()));
    let credential = kumi_ai::auth::store::OAuthCredential {
        access,
        refresh: "refresh-1".into(),
        expires: kumi_common::time::now_ms() as f64 + 86400000.,
        account_id: "acct-1".into(),
    };
    store.update("openai-codex", Box::new(move |_| async move { Ok(Some(Credential::Oauth(credential))) }.boxed_local())).await.unwrap();
}
#[tokio::test(flavor = "current_thread")]
async fn fast_uses_the_tier_the_models_list_offers_persists_and_reaches_the_request() {
    let f = Fixture::with_fetch(Env::new(), Rc::new(Chatgpt));
    sign_in_chatgpt(&f.store).await;
    let tier = |control: &ModelControl| {
        let control = control.clone();
        async move {
            let binding = control.binding().await.unwrap();
            let request =
                kumi_ai::binding::ModelRequest { instructions: "i".into(), messages: vec![], tools: vec![], session_id: "s".into() };
            (binding.prepare)(request).provider_options.unwrap()["openai"].get("serviceTier").cloned()
        }
    };
    f.control.choose("openai-codex/gpt-6-luna").await.unwrap();
    assert_eq!(f.control.set_fast(true).await.unwrap(), None, "Luna's list offers no faster tier");
    assert!(f.settings().get("fast").is_none());
    f.control.choose("openai-codex/gpt-6-astra").await.unwrap();
    assert_eq!(f.control.set_fast(true).await.unwrap().map(|t| t.name), Some("Fast".into()));
    assert_eq!(f.settings(), json!({"model":"openai-codex/gpt-6-astra","fast":true}));
    assert_eq!(f.control.current().fast.map(|t| t.name).as_deref(), Some("Fast"));
    assert_eq!(tier(&f.control).await, Some(json!("priority")));
    f.control.choose("openai-codex/gpt-6-luna").await.unwrap();
    assert_eq!(f.control.current().fast, None, "on, but this model has no faster tier");
    assert!(f.control.fast_enabled());
    assert_eq!(tier(&f.control).await, None);
    // A saved "on" turns off from a model without a tier too, so the next model doesn't get it unasked.
    assert_eq!(f.control.set_fast(false).await.unwrap(), None);
    assert_eq!(f.settings(), json!({"model":"openai-codex/gpt-6-luna"}));
    f.control.choose("openai-codex/gpt-6-astra").await.unwrap();
    assert_eq!(tier(&f.control).await, None);
}
#[tokio::test(flavor = "current_thread")]
async fn opencode_zen_and_go_share_new_keys_and_invalidate_the_current_binding() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    std::fs::write(&file, json!({"model":"opencode-go/some-model"}).to_string()).unwrap();
    let changes = Rc::new(Cell::new(0));
    let control = create_model_control(ModelControlOptions {
        store: Rc::new(open_credential_store(folder.path().join("auth.json"))),
        settings_file: file.to_string_lossy().into(),
        env: Env::new(),
        fetch: Some(Rc::new(Offline)),
        changed: Rc::new({
            let changes = changes.clone();
            move || {
                changes.set(changes.get() + 1);
                async { Ok(()) }.boxed_local()
            }
        }),
        say: None,
        installed: None,
        lists: None,
    });
    assert_eq!(
        control.save_key(ProviderId::parse("opencode").unwrap(), "oc-fixture-key-0001", None).await.unwrap(),
        ApiKeyCheck::Unreachable
    );
    assert_eq!(changes.get(), 1);
}
#[tokio::test(flavor = "current_thread")]
async fn a_saved_model_its_providers_list_no_longer_shows_is_said() {
    let f = Fixture::with_fetch(Env::new(), Rc::new(Chatgpt));
    sign_in_chatgpt(&f.store).await;
    f.control.choose("openai-codex/gpt-5.5").await.unwrap();
    assert_eq!(missing_model(&f.control).await.as_deref(), Some("ChatGPT no longer offers gpt-5.5 to your sign-in"));
    f.control.choose("openai-codex/gpt-6-luna").await.unwrap();
    assert_eq!(missing_model(&f.control).await, None);
    // Nothing new when the list can't be read (offline, signed out) or KUMI_MODEL picks the model.
    let offline = Fixture::with_fetch(Env::new(), Rc::new(Offline));
    sign_in_chatgpt(&offline.store).await;
    offline.control.choose("openai-codex/gpt-5.5").await.unwrap();
    assert_eq!(missing_model(&offline.control).await, None);
    f.control.choose("openai-codex/gpt-5.5").await.unwrap();
    assert!(f.control.sign_out(ProviderId::parse("openai-codex").unwrap()).await.unwrap());
    assert_eq!(missing_model(&f.control).await, None);
    let pinned = Fixture::with_fetch(Env::from([("KUMI_MODEL".into(), "openai-codex/gpt-5.5".into())]), Rc::new(Chatgpt));
    sign_in_chatgpt(&pinned.store).await;
    assert_eq!(missing_model(&pinned.control).await, None);
}
/// A provider or model server that never answers: its request ends only when the request's signal does, as Kumi's HTTP's.
struct Silent;
#[async_trait(?Send)]
impl Fetch for Silent {
    async fn fetch(&self, _: &str, init: FetchInit) -> Result<Response, LanguageModelError> {
        init.signal.unwrap_or_default().cancelled().await;
        Err(LanguageModelError::other("This operation was aborted"))
    }
}
#[tokio::test(flavor = "current_thread")]
async fn closing_ends_the_lookups_under_way_so_kumis_exit_doesnt_wait_on_them() {
    // As Kumi starts, the screen asks the saved model's provider for its list (with none saved, every provider and model
    // server too): a quit while one is slow to answer ends it at once, not at its 15 s (a probe's 1.5 s).
    let f = Fixture::with_fetch(Env::from([("ANTHROPIC_API_KEY".into(), GOOD.into())]), Rc::new(Silent));
    let started = std::time::Instant::now();
    let close = async {
        tokio::task::yield_now().await;
        f.control.close();
    };
    let (listed, servers, ()) = tokio::join!(f.control.models("anthropic", false), f.control.local(), close);
    assert!(started.elapsed() < std::time::Duration::from_millis(500), "{:?}", started.elapsed());
    assert!(listed.is_err());
    assert!(servers.is_empty());
    // One asked for once Kumi is closing ends as soon.
    assert!(f.control.models("anthropic", false).await.is_err());
}
#[tokio::test(flavor = "current_thread")]
async fn environment_model_choices_are_temporary_and_environment_keys_cannot_be_removed() {
    let f =
        Fixture::new(Env::from([("KUMI_MODEL".into(), "anthropic/claude-sonnet-5-5".into()), ("ANTHROPIC_API_KEY".into(), GOOD.into())]));
    assert!(f.control.current().pinned);
    assert_eq!(
        f.control.providers().await.unwrap().iter().find(|p| p.id == ProviderId::parse("anthropic").unwrap()).unwrap().via.as_deref(),
        Some("environment")
    );
    f.control.choose("anthropic/claude-haiku-4-5").await.unwrap();
    assert_eq!(f.control.current().model.as_deref(), Some("anthropic/claude-haiku-4-5"));
    assert_eq!(f.settings(), json!({}));
    assert!(!f.control.sign_out(ProviderId::parse("anthropic").unwrap()).await.unwrap());
    let none = Fixture::new(Env::new());
    assert!(none.control.binding().await.err().unwrap().to_string().contains("Choose a model to talk to: type /model"));
}
async fn ollama() -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buffer = [0; 4096];
                let (header_end, length) = loop {
                    let n = socket.read(&mut buffer).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buffer[..n]);
                    if let Some(end) = raw.windows(4).position(|s| s == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&raw[..end]);
                        let length = header
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        break (end + 4, length);
                    }
                };
                while raw.len() < header_end + length {
                    let n = socket.read(&mut buffer).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buffer[..n]);
                }
                let head = String::from_utf8_lossy(&raw[..header_end]);
                let path = head.split_whitespace().nth(1).unwrap();
                let body = serde_json::from_slice::<Value>(&raw[header_end..header_end + length]).unwrap_or(Value::Null);
                let (code, response) = match path {
                    "/api/version" => (200, json!({"version":"0.12.6"})),
                    "/api/tags" => (
                        200,
                        json!({"models":[{"name":"qwen3:8b","model":"qwen3:8b","details":{"parameter_size":"8B","quantization_level":"Q4_K_M"}},{"name":"gemma3:4b","model":"gemma3:4b","details":{"parameter_size":"8B","quantization_level":"Q4_K_M"}}]}),
                    ),
                    "/api/ps" => (200, json!({"models":[{"name":"qwen3:8b","model":"qwen3:8b"}]})),
                    "/api/show" => match body["model"].as_str() {
                        Some("qwen3:8b") => (200, json!({"capabilities":["completion","tools"],"model_info":{}})),
                        Some("gemma3:4b") => (200, json!({"capabilities":["completion","vision"],"model_info":{}})),
                        _ => (404, json!({"error":"not found"})),
                    },
                    _ => (404, json!({"error":"not found"})),
                };
                let response = response.to_string();
                let response = format!(
                    "HTTP/1.1 {code} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                    response.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (url, task)
}
struct NoStudio;
#[async_trait(?Send)]
impl Fetch for NoStudio {
    async fn fetch(&self, url: &str, init: FetchInit) -> Result<Response, LanguageModelError> {
        if url.starts_with("http://127.0.0.1:1234/") {
            return Err(LanguageModelError::other("connect ECONNREFUSED 127.0.0.1:1234"));
        }
        default_fetch().fetch(url, init).await
    }
}
#[tokio::test(flavor = "current_thread")]
async fn local_models_need_no_signin_choose_a_loaded_tool_model_and_explain_limitations_once() {
    tokio::task::LocalSet::new().run_until(async{
let(server,task)=ollama().await;let folder=tempfile::tempdir().unwrap();let file=folder.path().join("settings.json");let servers=json!([{"name":"llama.cpp","baseURL":"http://127.0.0.1:9/v1"}]);std::fs::write(&file,json!({"modelServers":servers}).to_string()).unwrap();let said=Rc::new(RefCell::new(Vec::new()));let make=|file:&std::path::Path,auth:&str|create_model_control(ModelControlOptions{store:Rc::new(open_credential_store(folder.path().join(auth))),settings_file:file.to_string_lossy().into(),env:Env::from([("OLLAMA_HOST".into(),server.clone())]),fetch:Some(Rc::new(NoStudio)),changed:Rc::new(||async{Ok(())}.boxed_local()),say:Some(Rc::new({let said=said.clone();move|message|said.borrow_mut().push(message)})),installed:Some(Rc::new(|_|false)),lists:None});let control=make(&file,"auth.json");assert_eq!(serde_json::to_value(control.local().await).unwrap(),json!([{"id":"ollama","name":"Ollama","where":"on this computer","running":true},{"id":"llama-cpp","name":"llama.cpp","where":"on this computer","running":false,"start":"Start it, or check its address (http://127.0.0.1:9/v1) in ~/.kumi/settings.json"}]));assert_eq!(control.models("ollama",false).await.unwrap().into_iter().map(|m|(m.id,m.description)).collect::<Vec<_>>(),vec![("ollama/qwen3:8b".into(),Some("8B · Q4_K_M · loaded".into())),("ollama/gemma3:4b".into(),Some("8B · Q4_K_M · can't change the Set".into()))]);let chosen=control.choose_default().await.unwrap().unwrap();assert_eq!(chosen.model.id,"ollama/qwen3:8b");assert_eq!(chosen.note,None);let mut current=serde_json::to_value(control.current()).unwrap();current.as_object_mut().unwrap().remove("efforts");assert_eq!(current,json!({"model":"ollama/qwen3:8b","provider":"ollama","name":"qwen3:8b","pinned":false,"where":"on this computer"}));assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(),json!({"model":"ollama/qwen3:8b","modelServers":servers}));assert_eq!(control.choose("ollama/gemma3:4b").await.unwrap().as_deref(),Some("gemma3:4b can't use tools, so Kumi can talk with it about your Set but can't change anything. qwen3:8b on Ollama can: /model chooses it."));assert_eq!(control.choose("ollama/gemma3:4b").await.unwrap(),None);assert_eq!(control.binding().await.unwrap().id,"ollama/gemma3:4b");assert!(said.borrow().is_empty());for(id,name)in[("ollama","Ollama"),("llama-cpp","llama.cpp"),("anthropic","Anthropic")]{assert_eq!(control.provider_name(id),name);}let racing=make(&folder.path().join("fresh-settings.json"),"fresh-auth.json");let(announced,bound)=tokio::join!(racing.choose_default(),racing.binding());assert_eq!(announced.unwrap().unwrap().model.id,"ollama/qwen3:8b");assert_eq!(bound.unwrap().id,"ollama/qwen3:8b");let later=make(&file,"auth.json");let binding=later.binding_with_info().await.unwrap();binding.asked.unwrap().await;tokio::task::yield_now().await;assert_eq!(said.borrow().len(),1);assert!(said.borrow()[0].starts_with("gemma3:4b can't use tools"));task.abort();
}).await;
}
/// A provider added after the first five, as Venice was: only this test's thread has it.
static ADDED: [ProviderRow; 1] = [ProviderRow {
    id: "acme",
    name: "Acme AI",
    short_name: "Acme",
    credential: "acme",
    key_env: &["ACME_API_KEY"],
    base_url: "https://api.acme.example.test/v1",
    ..API_KEY_ROW
}];
fn control_with(folder: &tempfile::TempDir, settings: Value) -> ModelControl {
    let settings_file = folder.path().join("settings.json");
    std::fs::write(&settings_file, settings.to_string()).unwrap();
    create_model_control(ModelControlOptions {
        store: Rc::new(open_credential_store(folder.path().join("auth.json"))),
        settings_file: settings_file.to_string_lossy().into_owned(),
        env: Env::new(),
        fetch: Some(Rc::new(Offline)),
        changed: Rc::new(|| async { Ok(()) }.boxed_local()),
        say: None,
        installed: Some(Rc::new(|_| false)),
        lists: None,
    })
}
#[tokio::test(flavor = "current_thread")]
async fn a_custom_server_keeps_its_id_and_hides_a_provider_added_later_that_has_it() {
    add_test_rows(&ADDED);
    let folder = tempfile::tempdir().unwrap();
    let control = control_with(
        &folder,
        json!({"model":"acme/qwen3-coder","modelServers":[{"name":"Acme","baseURL":"https://acme.example.test/v1"}]}),
    );
    // The model saved as the server's is still the server's.
    let current = control.current();
    assert_eq!((current.provider.as_deref(), current.r#where.as_deref()), (Some("acme"), Some("on acme.example.test")));
    assert_eq!(control.provider_name("acme"), "Acme");
    assert_eq!(control.cloud_provider("acme"), None);
    assert_eq!(missing_model(&control).await, None);
    // /login and the picker don't offer the provider it hides.
    let offered: Vec<_> = control.providers().await.unwrap().into_iter().map(|status| status.id.as_str()).collect();
    assert!(!offered.contains(&"acme") && offered.contains(&"venice"), "{offered:?}");
    // Without that server, the provider is offered, last, by its own name.
    let control = control_with(&folder, json!({"model":"acme/qwen3-coder"}));
    assert_eq!((control.current().provider.as_deref(), control.current().r#where), (Some("acme"), None));
    assert_eq!(control.provider_name("acme"), "Acme AI");
    assert_eq!(control.cloud_provider("acme"), ProviderId::parse("acme"));
    let offered: Vec<_> = control.providers().await.unwrap().into_iter().map(|status| status.id.as_str()).collect();
    assert_eq!(offered.last(), Some(&"acme"));
}
/// OpenAI's API for a turn: its list, then each request kept and answered; a model that can't use tools turns a
/// request with tools down, as a provider would.
struct ToolsApi {
    seen: Rc<RefCell<Vec<Value>>>,
}
#[async_trait(?Send)]
impl Fetch for ToolsApi {
    async fn fetch(&self, url: &str, init: FetchInit) -> Result<Response, LanguageModelError> {
        if url == "https://api.openai.com/v1/models" {
            return Ok(Response::json_response(
                200,
                json!({"data":[{"id":"gpt-fixture-chat","created":2},{"id":"gpt-fixture-tools","created":1}]}),
            ));
        }
        let body: Value = serde_json::from_str(init.body.as_deref().unwrap_or("{}")).unwrap();
        self.seen.borrow_mut().push(body.clone());
        Ok(if body["model"] == "gpt-fixture-tools" && body["tools"].is_array() {
            Response::json_response(400, json!({"error":{"message":"This model does not support tools."}}))
        } else {
            Response::json_response(400, json!({"error":{"message":"fixture rejection"}}))
        })
    }
}
fn turn() -> kumi_ai::binding::ModelRequest {
    kumi_ai::binding::ModelRequest {
        instructions: "fixture instructions".into(),
        messages: vec![kumi_ai::types::Message::user_text("tempo?")],
        tools: vec![kumi_ai::types::FunctionTool::new("get_tempo", "tempo", json!({"type":"object","properties":{}}))],
        session_id: "session-1".into(),
    }
}
#[tokio::test(flavor = "current_thread")]
async fn a_model_that_cant_use_tools_talks_without_them_whether_its_list_says_so_or_a_call_does() {
    // What models.dev says of the two, on this test's thread only.
    catalog::install(Arc::new(Catalog::read(&json!({"openai":{"models":{
        "gpt-fixture-chat":{"name":"Fixture Chat","tool_call":false},
        "gpt-fixture-tools":{"name":"Fixture Tools","tool_call":true,"reasoning_options":[{"type":"effort","values":["high"]}]}
    }}}))));
    let seen = Rc::new(RefCell::new(vec![]));
    let f =
        Fixture::with_fetch(Env::from([("OPENAI_API_KEY".into(), "key-fixture-value".into())]), Rc::new(ToolsApi { seen: seen.clone() }));
    let listed = f.control.models("openai", false).await.unwrap();
    assert_eq!(
        listed.iter().map(|m| (m.name.as_str(), m.tools)).collect::<Vec<_>>(),
        [("Fixture Chat", Some(false)), ("Fixture Tools", Some(true))]
    );
    let no_tools = "This model can't use tools here: you see the Set only as it's described above";
    // Its list says it can't: chosen, Kumi says so once, and its requests go without tools.
    assert_eq!(
        f.control.choose("openai/gpt-fixture-chat").await.unwrap().as_deref(),
        Some(
            "Fixture Chat can't use tools, so Kumi can talk with it about your Set but can't change anything. /model chooses one that can."
        )
    );
    let binding = f.control.binding().await.unwrap();
    assert!(binding.model.do_stream((binding.prepare)(turn())).await.is_err());
    let body = seen.borrow().last().unwrap().clone();
    assert!(body.get("tools").is_none(), "{body}");
    assert!(body["instructions"].as_str().unwrap().contains(no_tools), "{body}");
    // Its list says it can, but a call is turned down for its tools: the turn says so, and from then on it's sent none.
    assert_eq!(f.control.choose("openai/gpt-fixture-tools").await.unwrap(), None);
    f.control.set_effort(Some(Effort::High)).await.unwrap();
    let binding = f.control.binding().await.unwrap();
    let refused = binding.model.do_stream((binding.prepare)(turn())).await.err().unwrap().to_string();
    assert_eq!(seen.borrow().last().unwrap()["reasoning"]["effort"], "high", "the catalog knows this model even if the SDK doesn't");
    assert!(refused.starts_with("Fixture Tools can't use tools, so Kumi can talk with it about your Set"), "{refused}");
    assert!(seen.borrow().last().unwrap()["tools"].is_array());
    assert!(binding.model.do_stream((binding.prepare)(turn())).await.err().unwrap().to_string().contains("fixture rejection"));
    let body = seen.borrow().last().unwrap().clone();
    assert!(body.get("tools").is_none() && body["instructions"].as_str().unwrap().contains(no_tools), "{body}");
    // The same model bound again (a new kernel) remembers it for the session.
    let again = f.control.binding_for("openai/gpt-fixture-tools").await.unwrap();
    let _ = again.model.do_stream((again.prepare)(turn())).await;
    assert!(seen.borrow().last().unwrap().get("tools").is_none());
}
/// A custom server that takes Responses: its list, then each request kept.
struct ResponsesBox {
    seen: Rc<RefCell<Vec<String>>>,
}
#[async_trait(?Send)]
impl Fetch for ResponsesBox {
    async fn fetch(&self, url: &str, _: FetchInit) -> Result<Response, LanguageModelError> {
        self.seen.borrow_mut().push(url.into());
        Ok(if url.ends_with("/models") {
            Response::json_response(200, json!({"data":[{"id":"gpt-local"}]}))
        } else {
            Response::json_response(400, json!({"error":{"message":"fixture rejection"}}))
        })
    }
}
#[tokio::test(flavor = "current_thread")]
async fn a_custom_server_that_takes_responses_is_sent_responses() {
    let folder = tempfile::tempdir().unwrap();
    let settings_file = folder.path().join("settings.json");
    let servers = json!([{"name":"Box","baseURL":"http://192.168.1.30:8000/v1","format":"responses"}]);
    std::fs::write(&settings_file, json!({"modelServers":servers}).to_string()).unwrap();
    let seen = Rc::new(RefCell::new(vec![]));
    let control = create_model_control(ModelControlOptions {
        store: Rc::new(open_credential_store(folder.path().join("auth.json"))),
        settings_file: settings_file.to_string_lossy().into_owned(),
        env: Env::new(),
        fetch: Some(Rc::new(ResponsesBox { seen: seen.clone() })),
        changed: Rc::new(|| async { Ok(()) }.boxed_local()),
        say: None,
        installed: Some(Rc::new(|_| false)),
        lists: None,
    });
    let listed = control.models("box", false).await.unwrap();
    assert_eq!(
        listed.iter().map(|m| (m.id.as_str(), m.facts_from)).collect::<Vec<_>>(),
        [("box/gpt-local", Some(kumi_ai::providers::models::FactsFrom::Guess))]
    );
    assert_eq!(control.choose("box/gpt-local").await.unwrap(), None);
    let binding = control.binding().await.unwrap();
    assert!(binding.model.do_stream((binding.prepare)(turn())).await.is_err());
    assert_eq!(seen.borrow().last().map(String::as_str), Some("http://192.168.1.30:8000/v1/responses"));
}
#[tokio::test(flavor = "current_thread")]
async fn a_key_from_the_environment_names_the_variable_it_came_from() {
    let f = Fixture::new(Env::from([("GOOGLE_API_KEY".into(), "google-fixture-key".into())]));
    let gemini = f.control.providers().await.unwrap().into_iter().find(|p| p.id.as_str() == "gemini").unwrap();
    assert_eq!((gemini.via.as_deref(), gemini.key_env.as_deref()), (Some("environment"), Some("GOOGLE_API_KEY")));
    // Not signed in, it names the first variable it would read.
    let openrouter = f.control.providers().await.unwrap().into_iter().find(|p| p.id.as_str() == "openrouter").unwrap();
    assert_eq!((openrouter.signed_in, openrouter.key_env.as_deref()), (false, Some("OPENROUTER_API_KEY")));
}

/// What a fetch was asked, each method and address, answering as Anthropic does.
#[derive(Default)]
struct Asked(RefCell<Vec<(String, String)>>);
#[async_trait(?Send)]
impl Fetch for Asked {
    async fn fetch(&self, url: &str, init: FetchInit) -> Result<Response, LanguageModelError> {
        self.0.borrow_mut().push((init.method.clone(), url.to_string()));
        Anthropic.fetch(url, init).await
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_message_begun_readies_its_cloud_model_and_its_connection_once_and_says_nothing_when_it_cant() {
    let asked = Rc::new(Asked::default());
    let f = Fixture::with_fetch(Env::new(), asked.clone());
    // No model chosen: nothing asked, and none chosen by it.
    f.control.warm().await;
    assert!(asked.0.borrow().is_empty());
    assert_eq!(f.control.current().model, None);
    // A model chosen, but not signed in: nothing asked, nothing changed.
    std::fs::write(&f.settings_file, r#"{"model":"anthropic/claude-sonnet-5-5"}"#).unwrap();
    let f = Fixture { control: kumi::models::create_model_control(options_like(&f, asked.clone())), ..f };
    f.control.warm().await;
    assert!(asked.0.borrow().is_empty());
    // Signed in: the model's binding is made and its provider's address asked once (a HEAD), not again while typing on.
    f.store.update("anthropic", Box::new(|_| async { Ok(Some(Credential::ApiKey { key: GOOD.into() })) }.boxed_local())).await.unwrap();
    let f = Fixture { control: kumi::models::create_model_control(options_like(&f, asked.clone())), ..f };
    f.control.warm().await;
    f.control.warm().await;
    assert_eq!(*asked.0.borrow(), [("HEAD".to_string(), "https://api.anthropic.com/v1".to_string())]);
    assert_eq!(f.changes.get(), 0, "nothing the producer sees changed");
    assert_eq!(f.control.current().model.as_deref(), Some("anthropic/claude-sonnet-5-5"));
}

/// The options a fixture's control was made with, on `fetch`.
fn options_like(f: &Fixture, fetch: Rc<dyn Fetch>) -> ModelControlOptions {
    ModelControlOptions {
        store: f.store.clone(),
        settings_file: f.settings_file.clone(),
        env: Env::new(),
        fetch: Some(fetch),
        changed: Rc::new({
            let changes = f.changes.clone();
            move || {
                changes.set(changes.get() + 1);
                async { Ok(()) }.boxed_local()
            }
        }),
        say: None,
        installed: Some(Rc::new(|_| false)),
        lists: None,
    }
}
/// ChatGPT's model list as the test sets it now, with the asks for it counted. While held, an ask waits; while
/// refused, it's answered as a sign-in ChatGPT no longer takes.
struct Listing {
    models: RefCell<Value>,
    asks: Cell<usize>,
    held: Cell<bool>,
    refused: Cell<bool>,
}
impl Listing {
    fn new(models: Value) -> Rc<Self> {
        Rc::new(Self { models: RefCell::new(models), asks: Cell::new(0), held: Cell::new(false), refused: Cell::new(false) })
    }
}
#[async_trait(?Send)]
impl Fetch for Listing {
    async fn fetch(&self, url: &str, _: FetchInit) -> Result<Response, LanguageModelError> {
        let custom = url == "http://localhost:4444/v1/models";
        if !custom && !url.starts_with("https://chatgpt.com/backend-api/codex/models") {
            return Ok(Response::text_response(404, ""));
        }
        self.asks.set(self.asks.get() + 1);
        let answer = self.models.borrow().clone();
        while self.held.get() {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        if self.refused.get() {
            return Ok(Response::json_response(401, json!({"error": {"message": "Your authentication token has expired."}})));
        }
        Ok(Response::json_response(200, if custom { json!({"data":answer}) } else { json!({"models": answer}) }))
    }
}
/// A ChatGPT model's row: its slug, whether it lists the faster tier, and whether the list shows it.
fn row(slug: &str, fast: bool, shown: bool) -> Value {
    let tiers = if fast { json!([{"id":"priority","name":"Fast","description":"2x speed"}]) } else { json!([]) };
    json!({"slug": slug, "display_name": slug, "priority": 1, "visibility": if shown { "list" } else { "hide" }, "service_tiers": tiers})
}
async fn sign_in_chatgpt_as(store: &Rc<dyn CredentialStore>, account: &str) {
    sign_in_chatgpt(store).await;
    let account = account.to_string();
    store
        .update(
            "openai-codex",
            Box::new(move |saved| {
                async move {
                    let Some(Credential::Oauth(mut credential)) = saved else { unreachable!("signed in above") };
                    credential.account_id = account;
                    Ok(Some(Credential::Oauth(credential)))
                }
                .boxed_local()
            }),
        )
        .await
        .unwrap();
}
/// A run of Kumi in `folder`: its sign-ins, settings and kept lists there.
fn run_in(folder: &std::path::Path, fetch: Rc<dyn Fetch>) -> (ModelControl, Rc<dyn CredentialStore>) {
    let (control, store, _) = run_counting(folder, fetch);
    (control, store)
}
/// `run_in`, counting the times the model's binding changed (the session's kernel is rebuilt for each).
fn run_counting(folder: &std::path::Path, fetch: Rc<dyn Fetch>) -> (ModelControl, Rc<dyn CredentialStore>, Rc<Cell<usize>>) {
    let store: Rc<dyn CredentialStore> = Rc::new(open_credential_store(folder.join("auth.json")));
    let changes = Rc::new(Cell::new(0));
    let control = create_model_control(ModelControlOptions {
        store: store.clone(),
        settings_file: folder.join("settings.json").to_string_lossy().into(),
        env: Env::new(),
        fetch: Some(fetch),
        changed: Rc::new({
            let changes = changes.clone();
            move || {
                changes.set(changes.get() + 1);
                async { Ok(()) }.boxed_local()
            }
        }),
        say: None,
        installed: Some(Rc::new(|_| false)),
        lists: Some(kumi::model_lists::KeptLists::new(folder.join("cache").join("model-lists.json"))),
    });
    (control, store, changes)
}
fn slugs(listed: &[kumi_ai::providers::models::ModelInfo]) -> Vec<String> {
    listed.iter().map(|info| info.model.clone()).collect()
}
async fn until(what: &str, done: impl Fn() -> bool) {
    let began = std::time::Instant::now();
    while !done() {
        assert!(began.elapsed() < std::time::Duration::from_secs(5), "{what} never happened");
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
}
#[tokio::test(flavor = "current_thread")]
async fn a_saved_effort_is_checked_on_restart_and_when_the_same_model_changes_its_levels() {
    async fn requested(control: &ModelControl) -> Option<Value> {
        let binding = control.binding().await.unwrap();
        let request = kumi_ai::binding::ModelRequest { instructions: "i".into(), messages: vec![], tools: vec![], session_id: "s".into() };
        (binding.prepare)(request).provider_options.unwrap()["openai"].get("reasoningEffort").cloned()
    }
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let mut astra = row("gpt-6.3-astra", false, true);
            astra["supported_reasoning_levels"] = json!([{"effort":"high"}, {"effort":"max"}]);
            let list = Listing::new(json!([astra]));
            let (first, store) = run_in(folder.path(), list.clone());
            sign_in_chatgpt(&store).await;
            first.choose_default().await.unwrap().unwrap();
            first.set_effort(Some(Effort::Max)).await.unwrap();
            assert_eq!(requested(&first).await, Some(json!("max")));
            list.models.borrow_mut()[0]["supported_reasoning_levels"] = json!([{"effort":"high"}]);
            let (next, _, changes) = run_counting(folder.path(), list.clone());
            list.held.set(true);
            next.models("openai-codex", false).await.unwrap();
            assert_eq!(next.current().effort, None, "the kept list cannot authorize yesterday's max");
            until("a new list is in flight", || list.asks.get() == 2).await;
            let mut binding = Box::pin(requested(&next));
            assert!(futures::poll!(&mut binding).is_pending());
            // Another refresh supersedes the first look before that look answers the waiting binding.
            let mut refresh = Box::pin(next.models("openai-codex", true));
            assert!(futures::poll!(&mut refresh).is_pending());
            list.held.set(false);
            assert_eq!(binding.await, None, "don't send yesterday's max");
            refresh.await.unwrap();
            assert_eq!(next.current().effort, None);
            next.set_effort_name(Some("high")).await.unwrap();
            assert!(next.set_effort_name(Some("max")).await.is_err());
            assert_eq!(requested(&next).await, Some(json!("high")));
            let before = changes.get();
            list.models.borrow_mut()[0]["supported_reasoning_levels"] = json!([]);
            next.models("openai-codex", true).await.unwrap();
            assert_eq!(changes.get(), before + 1, "the running conversation needs a new binding");
            assert_eq!(next.current().effort, None);
            assert_eq!(requested(&next).await, None);
            assert!(kumi::config::read_settings(&folder.path().join("settings.json").to_string_lossy()).effort.is_none());
            next.set_effort(None).await.unwrap();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_late_list_cannot_reinstate_or_retire_a_newer_effort_choice() {
    for provider in ["openai-codex", "box"] {
        let folder = tempfile::tempdir().unwrap();
        let mut model = row("gpt-6.3-astra", false, true);
        model["id"] = model["slug"].clone();
        model["supported_reasoning_levels"] = json!([{"effort":"high"}]);
        let list = Listing::new(json!([model]));
        let settings = json!({"modelServers":[{"name":"Box","baseURL":"http://localhost:4444/v1","format":"responses"}]});
        std::fs::write(folder.path().join("settings.json"), settings.to_string()).unwrap();
        let (control, store) = run_in(folder.path(), list.clone());
        sign_in_chatgpt(&store).await;
        control.choose(&format!("{provider}/gpt-6.3-astra")).await.unwrap();
        list.held.set(true);
        let mut slow = Box::pin(control.models(provider, true));
        while list.asks.get() == 0 {
            assert!(futures::poll!(&mut slow).is_pending());
            tokio::task::yield_now().await;
        }
        list.models.borrow_mut()[0]["supported_reasoning_levels"] = json!([{"effort":"max"}]);
        list.held.set(false);
        control.models(provider, true).await.unwrap();
        control.set_effort(Some(Effort::Max)).await.unwrap();
        slow.await.unwrap();
        assert_eq!(control.current().effort, Some(Effort::Max));
        assert!(control.set_effort(Some(Effort::High)).await.is_err());
    }
}
#[tokio::test(flavor = "current_thread")]
async fn an_incomplete_local_listing_suspends_the_setting_and_a_messages_server_uses_its_own_levels() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    let settings = json!({"model":"box/new", "effort":"high", "modelServers":[{"name":"Box","baseURL":"http://localhost:4444/v1","format":"anthropic"}]});
    std::fs::write(&file, settings.to_string()).unwrap();
    let list = Listing::new(json!([{"id":"new"}]));
    let (control, _) = run_in(folder.path(), list.clone());
    control.models("box", true).await.unwrap();
    assert_eq!(control.current().effort, None);
    assert_eq!(kumi::config::read_settings(&file.to_string_lossy()).effort, Some(Effort::High));
    *list.models.borrow_mut() =
        json!([{"id":"new", "supported_reasoning_levels":["max"], "capabilities":{"effort":{"supported":true,"high":{"supported":true}}}}]);
    control.models("box", true).await.unwrap();
    assert_eq!(control.current().effort, Some(Effort::High));
    assert!(control.set_effort(Some(Effort::Max)).await.is_err());
    let binding = control.binding().await.unwrap();
    assert_eq!((binding.prepare)(turn()).provider_options.unwrap()["anthropic"]["effort"], "high");
    list.models.borrow_mut()[0]["capabilities"]["effort"]["supported"] = json!(false);
    control.models("box", true).await.unwrap();
    assert!(control.current().efforts.is_empty());
    assert_eq!(kumi::config::read_settings(&file.to_string_lossy()).effort, None);
}

/// A list kept by the run before is what the next run reads at once (`/fast`'s tier, `/model`), without waiting for
/// the provider. The provider is asked again behind it, and its answer, changed since, is what Kumi knows once it lands.
#[tokio::test(flavor = "current_thread")]
async fn a_kept_list_answers_at_once_and_the_providers_own_comes_in_behind_it() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let listing = Listing::new(json!([row("gpt-6-astra", true, true), row("gpt-6-luna", false, true)]));
            let (first, store) = run_in(folder.path(), listing.clone());
            sign_in_chatgpt(&store).await;
            assert_eq!(slugs(&first.models("openai-codex", false).await.unwrap()), ["gpt-6-astra", "gpt-6-luna"]);
            assert_eq!(listing.asks.get(), 1);
            // The next run: the provider's answer is held back, and has changed (Astra's faster tier gone, Nova new).
            listing.held.set(true);
            *listing.models.borrow_mut() = json!([row("gpt-6-astra", false, true), row("gpt-6-nova", false, true)]);
            let (next, _, changes) = run_counting(folder.path(), listing.clone());
            assert_eq!(slugs(&next.models("openai-codex", false).await.unwrap()), ["gpt-6-astra", "gpt-6-luna"]);
            next.choose("openai-codex/gpt-6-astra").await.unwrap();
            assert_eq!(next.set_fast(true).await.unwrap().map(|tier| tier.id).as_deref(), Some("priority"));
            let bound = changes.get();
            until("the provider asked again", || listing.asks.get() == 2).await;
            listing.held.set(false);
            until("its answer known", || next.current().fast.is_none()).await;
            // Astra's tier is gone: the model is bound again (the session's next message goes without it).
            until("bound again", || changes.get() == bound + 1).await;
            assert_eq!(slugs(&next.models("openai-codex", false).await.unwrap()), ["gpt-6-astra", "gpt-6-nova"]);
            assert_eq!(listing.asks.get(), 2, "asked once behind the kept list");
            // And kept for the run after.
            let (after, _) = run_in(folder.path(), listing.clone());
            assert_eq!(slugs(&after.models("openai-codex", false).await.unwrap()), ["gpt-6-astra", "gpt-6-nova"]);
        })
        .await;
}
/// A kept list is read only for the sign-in that listed it, by the Kumi that kept it, within a week: otherwise Kumi
/// waits for the provider, as when nothing's kept. The file holds neither the account nor any key.
#[tokio::test(flavor = "current_thread")]
async fn a_kept_list_is_only_for_the_sign_in_and_the_kumi_that_kept_it() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let listing = Listing::new(json!([row("gpt-6-astra", true, true)]));
            let (first, store) = run_in(folder.path(), listing.clone());
            sign_in_chatgpt_as(&store, "acct-1").await;
            first.models("openai-codex", false).await.unwrap();
            let file = folder.path().join("cache").join("model-lists.json");
            let kept = std::fs::read_to_string(&file).unwrap();
            assert!(!kept.contains("acct-1") && !kept.contains("refresh-1") && !kept.contains("e30."), "{kept}");
            *listing.models.borrow_mut() = json!([row("gpt-6-nova", false, true)]);
            // Another account: listed for it, not read from what acct-1's sign-in kept.
            let (other, store) = run_in(folder.path(), listing.clone());
            sign_in_chatgpt_as(&store, "acct-2").await;
            assert_eq!(slugs(&other.models("openai-codex", false).await.unwrap()), ["gpt-6-nova"]);
            assert_eq!(listing.asks.get(), 2);
            // Back on acct-1 with what acct-2 kept: listed again. Then kept by another Kumi, or more than a week ago.
            sign_in_chatgpt_as(&store, "acct-1").await;
            *listing.models.borrow_mut() = json!([row("gpt-6-astra", true, true)]);
            assert_eq!(slugs(&run_in(folder.path(), listing.clone()).0.models("openai-codex", false).await.unwrap()), ["gpt-6-astra"]);
            assert_eq!(listing.asks.get(), 3);
            let mut asks = 3;
            for (field, value) in [("kumi", json!("0.0.1")), ("at", json!(kumi_common::time::now_ms() - 8 * 24 * 3600 * 1000))] {
                let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
                kept["lists"]["openai-codex"][field] = value;
                std::fs::write(&file, kept.to_string()).unwrap();
                run_in(folder.path(), listing.clone()).0.models("openai-codex", false).await.unwrap();
                asks += 1;
                assert_eq!(listing.asks.get(), asks, "{field}");
            }
            // Kept as it should be: read at once, then asked behind it.
            let (fresh, _) = run_in(folder.path(), listing.clone());
            fresh.models("openai-codex", false).await.unwrap();
            until("asked behind it", || listing.asks.get() == asks + 1).await;
        })
        .await;
}
/// The saved model is checked against the list the provider gives this run (#328), never against one kept from an
/// earlier run, which may still show it.
#[tokio::test(flavor = "current_thread")]
async fn a_saved_model_is_checked_against_this_runs_list_not_a_kept_one() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let listing = Listing::new(json!([row("gpt-5.5", false, true), row("gpt-6-luna", false, true)]));
            let (first, store) = run_in(folder.path(), listing.clone());
            sign_in_chatgpt(&store).await;
            first.choose("openai-codex/gpt-5.5").await.unwrap();
            assert_eq!(missing_model(&first).await, None);
            // ChatGPT hides it now; the next run's kept list still shows it.
            listing.held.set(true);
            *listing.models.borrow_mut() = json!([row("gpt-5.5", false, false), row("gpt-6-luna", false, true)]);
            let (next, _) = run_in(folder.path(), listing.clone());
            assert_eq!(slugs(&next.models("openai-codex", false).await.unwrap()), ["gpt-5.5", "gpt-6-luna"]);
            listing.held.set(false);
            assert_eq!(missing_model(&next).await.as_deref(), Some("ChatGPT no longer offers gpt-5.5 to your sign-in"));
            assert_eq!(listing.asks.get(), 2, "the check waited for the ask under way, not a second one");
        })
        .await;
}
/// A sign-in that changes (a key saved, ChatGPT signed out) lets go of what its providers kept.
#[tokio::test(flavor = "current_thread")]
async fn a_sign_in_that_changes_lets_go_of_its_kept_lists() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let listing = Listing::new(json!([row("gpt-6-astra", true, true)]));
            let (control, store) = run_in(folder.path(), listing.clone());
            sign_in_chatgpt(&store).await;
            control.models("openai-codex", false).await.unwrap();
            let file = folder.path().join("cache").join("model-lists.json");
            let kept = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap()["lists"].clone();
            assert!(kept()["openai-codex"].is_object());
            assert!(control.sign_out(ProviderId::parse("openai-codex").unwrap()).await.unwrap());
            assert!(kept()["openai-codex"].is_null(), "{}", kept());
        })
        .await;
}
/// A kept list never hides a sign-in the provider now refuses: once its refusal comes in behind the kept list, the kept
/// list goes, and the next look asks again and says so (`/model`'s "refused"), as without one.
#[tokio::test(flavor = "current_thread")]
async fn a_kept_list_never_hides_a_refused_sign_in() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let listing = Listing::new(json!([row("gpt-6-astra", true, true)]));
            let (first, store) = run_in(folder.path(), listing.clone());
            sign_in_chatgpt(&store).await;
            first.models("openai-codex", false).await.unwrap();
            listing.refused.set(true);
            let (next, _) = run_in(folder.path(), listing.clone());
            assert_eq!(slugs(&next.models("openai-codex", false).await.unwrap()), ["gpt-6-astra"], "kept, at once");
            let file = folder.path().join("cache").join("model-lists.json");
            let kept = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap()["lists"]["openai-codex"].clone();
            until("the refusal let go of the kept list", || kept().is_null()).await;
            let error = next.models("openai-codex", false).await.unwrap_err();
            assert_eq!(error.kumi().map(|failure| failure.kind), Some(FailureKind::Auth), "{error:?}");
        })
        .await;
}
/// With no model chosen, the default comes from the list the provider gives this run, never one kept from an earlier
/// run: a model gone since isn't chosen.
#[tokio::test(flavor = "current_thread")]
async fn a_default_model_is_chosen_from_this_runs_list_not_a_kept_one() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let listing = Listing::new(json!([row("gpt-5.5", false, true), row("gpt-6-luna", false, true)]));
            let (first, store) = run_in(folder.path(), listing.clone());
            sign_in_chatgpt(&store).await;
            first.models("openai-codex", false).await.unwrap();
            *listing.models.borrow_mut() = json!([row("gpt-5.5", false, false), row("gpt-6-luna", false, true)]);
            let (next, _) = run_in(folder.path(), listing.clone());
            let chosen = next.choose_default().await.unwrap().unwrap();
            assert_eq!(chosen.model.id, "openai-codex/gpt-6-luna");
        })
        .await;
}
