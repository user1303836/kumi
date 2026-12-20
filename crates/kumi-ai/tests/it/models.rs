use async_trait::async_trait;
use kumi_ai::{
    auth::store::{open_credential_store, Credential, FileCredentialStore, OAuthCredential},
    error::LanguageModelError,
    http::{Fetch, FetchInit, Headers, Response},
    providers::{
        models::{check_api_key, list_models, ApiKeyCheck, ListOptions, Transport},
        Effort, ProviderId,
    },
};
use kumi_common::time::now_ms;
use kumi_types::errors::{FailureKind, RuntimeError};
use serde_json::{json, Value};
use std::{cell::RefCell, rc::Rc};
struct Server {
    seen: Rc<RefCell<Vec<(String, Headers)>>>,
    respond: Rc<dyn Fn(&str, &Headers) -> Result<Response, LanguageModelError>>,
}
#[async_trait(?Send)]
impl Fetch for Server {
    async fn fetch(&self, url: &str, init: FetchInit) -> Result<Response, LanguageModelError> {
        self.seen.borrow_mut().push((url.into(), init.headers.clone()));
        (self.respond)(url, &init.headers)
    }
}
fn server(
    respond: impl Fn(&str, &Headers) -> Result<Response, LanguageModelError> + 'static,
) -> (Rc<dyn Fetch>, Rc<RefCell<Vec<(String, Headers)>>>) {
    let seen = Rc::new(RefCell::new(vec![]));
    (Rc::new(Server { seen: seen.clone(), respond: Rc::new(respond) }), seen)
}
fn store() -> (tempfile::TempDir, Rc<FileCredentialStore>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Rc::new(open_credential_store(dir.path().join("auth.json")));
    (dir, store)
}
fn opts(store: Rc<FileCredentialStore>, fetch: Rc<dyn Fetch>) -> ListOptions {
    ListOptions { store, fetch: Some(fetch), env: None, signal: None }
}
#[tokio::test]
async fn chatgpt_catalog_keeps_priority_zero_and_its_supported_effort_levels() {
    let (_dir, store) = store();
    store
        .update_with("openai-codex", |_| async {
            Ok(Some(Credential::Oauth(OAuthCredential {
                access: "access".into(),
                refresh: "refresh-1".into(),
                expires: now_ms() as f64 + 86400000.,
                account_id: "acct-1".into(),
            })))
        })
        .await
        .unwrap();
    let (fetch, seen) = server(|url, _| {
        assert_eq!(url, "https://chatgpt.com/backend-api/codex/models?client_version=1.0.0");
        Ok(Response::json_response(
            200,
            json!({"models":[
                {"slug":"gpt-6-luna","display_name":"GPT-6 Luna","description":"Fast","priority":3,"visibility":"list","default_reasoning_level":"low","supported_reasoning_levels":[{"effort":"low","description":"Quick"},{"effort":"medium"}]},
                {"slug":"gpt-reserve","display_name":"Reserve","priority":0,"visibility":"hide"},
                {"slug":"gpt-6-astra","display_name":"GPT-6 Astra","priority":1,"visibility":"list","default_reasoning_level":"medium","supported_reasoning_levels":[{"effort":"low"},{"effort":"medium"},{"effort":"high"},{"effort":"xhigh"},{"effort":"turbo"},{"effort":"high"}],"service_tiers":[{"id":"priority","name":"Fast","description":"2x speed, increased usage"},{"id":"no spaces allowed","name":"Odd"}]},
                {"slug":"gpt-6-nova","display_name":"GPT-6 Nova","priority":0,"visibility":"list"},
                {"slug":"gpt-6-draft","display_name":"GPT-6 Draft","visibility":"list","default_reasoning_level":"max","supported_reasoning_levels":[]}
            ]}),
        ))
    });
    let models = list_models(ProviderId::parse("openai-codex").unwrap(), opts(store, fetch)).await.unwrap();
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["openai-codex/gpt-6-nova", "openai-codex/gpt-6-astra", "openai-codex/gpt-6-luna", "openai-codex/gpt-6-draft"]
    );
    assert_eq!(models[1].efforts.iter().map(|e| e.effort).collect::<Vec<_>>(), [Effort::Low, Effort::Medium, Effort::High, Effort::Xhigh]);
    assert_eq!(models[1].default_effort, Some(Effort::Medium));
    assert_eq!(models[3].default_effort, None);
    assert_eq!(
        serde_json::to_value(&models[1].service_tiers).unwrap(),
        json!([{"id":"priority","name":"Fast","description":"2x speed, increased usage"}]),
        "the faster tier the list names, read as it is"
    );
    // What ChatGPT's list says, as it says it; models.dev adds what it knows of the model beside.
    let mut luna = serde_json::to_value(&models[2]).unwrap();
    assert_eq!(luna["factsFrom"], "provider");
    for added in ["tools", "context", "reasoning", "inputs", "maxOutput", "cost", "factsFrom"] {
        luna.as_object_mut().unwrap().remove(added);
    }
    assert_eq!(
        luna,
        json!({"id":"openai-codex/gpt-6-luna","provider":"openai-codex","model":"gpt-6-luna","name":"GPT-6 Luna","description":"Fast","efforts":[{"effort":"low","description":"Quick"},{"effort":"medium"}],"defaultEffort":"low"})
    );
    let seen = seen.borrow();
    assert_eq!(seen[0].1["chatgpt-account-id"], "acct-1");
    assert_eq!(seen[0].1["originator"], "kumi");
    assert!(seen[0].1["user-agent"].starts_with("kumi/"));
}
#[tokio::test]
async fn saved_or_environment_keys_list_models_with_provider_capabilities_and_filters() {
    let (_dir, store) = store();
    let (fetch, _) = server(|_, _| panic!("missing credentials must fail before network"));
    assert!(
        matches!(list_models(ProviderId::parse("anthropic").unwrap(),opts(store.clone(),fetch)).await,Err(RuntimeError::Kumi(e))if e.kind==FailureKind::Auth&&e.provider.as_deref()==Some("anthropic"))
    );
    store.update_with("anthropic", |_| async { Ok(Some(Credential::ApiKey { key: "sk-ant-saved-0000".into() })) }).await.unwrap();
    let (fetch, seen) = server(|url, headers| {
        Ok(match url {
            "https://api.anthropic.com/v1/models?limit=100" if headers["x-api-key"] == "sk-ant-saved-0000" => Response::json_response(
                200,
                json!({"data":[
            {"id":"claude-sonnet-5-5","display_name":"Claude Sonnet 5.5","capabilities":{"effort":{"supported":true,"low":{"supported":true},"medium":{"supported":true},"high":{"supported":true},"xhigh":{"supported":true},"max":{"supported":true}}}},
            {"id":"claude-opus-4-5","display_name":"Claude Opus 4.5","capabilities":{"effort":{"supported":true,"low":{"supported":true},"medium":{"supported":true},"high":{"supported":true}}}},
            {"id":"claude-haiku-4-5","display_name":"Claude Haiku 4.5","capabilities":{"effort":{"supported":false}}},
            {"id":"claude-fable-5-1","display_name":"Claude Fable 5.1"},{"id":"claude-future","display_name":"Claude Future"}]}),
            ),
            "https://api.anthropic.com/v1/models?limit=100" => {
                Response::json_response(401, json!({"error":{"message":"invalid x-api-key"}}))
            }
            "https://api.openai.com/v1/models" => Response::json_response(
                200,
                json!({"data":[{"id":"gpt-6-luna","created":2,"supported_reasoning_levels":["low","high","high","invalid"],"default_reasoning_level":"max"},{"id":"gpt-realtime-6","created":3},{"id":"text-embedding-4","created":4},{"id":"o5-mini","created":1},{"id":"gpt-6-astra","created":5},{"id":"gpt-6-unlisted","created":4}]}),
            ),
            "https://opencode.ai/zen/v1/models" => {
                Response::json_response(200, json!({"data":[{"id":"claude-sonnet-5-5"},{"id":"gemini-3.5-pro"},{"id":"kimi-k2.6"}]}))
            }
            _ => Response::text_response(404, "not found"),
        })
    });
    let models = list_models(ProviderId::parse("anthropic").unwrap(), opts(store.clone(), fetch.clone())).await.unwrap();
    assert_eq!(
        models
            .iter()
            .map(|m| (m.name.as_str(), m.efforts.iter().map(|e| e.effort.as_str()).collect::<Vec<_>>().join(" ")))
            .collect::<Vec<_>>(),
        [
            ("Claude Sonnet 5.5", "low medium high xhigh max".into()),
            ("Claude Opus 4.5", "low medium high".into()),
            ("Claude Haiku 4.5", "".into()),
            ("Claude Fable 5.1", "low medium high xhigh max".into()),
            ("Claude Future", "".into())
        ]
    );
    let mut options = opts(store.clone(), fetch.clone());
    options.env = Some([("OPENAI_API_KEY".into(), "sk-env-openai".into())].into());
    let models = list_models(ProviderId::parse("openai").unwrap(), options).await.unwrap();
    assert_eq!(models.iter().map(|m| m.model.as_str()).collect::<Vec<_>>(), ["gpt-6-astra", "gpt-6-unlisted", "gpt-6-luna", "o5-mini"]);
    assert_eq!(models[0].efforts.len(), 5, "the catalog supplies the list");
    assert_eq!(models[2].efforts.iter().map(|level| level.effort).collect::<Vec<_>>(), [Effort::Low, Effort::High]);
    assert_eq!(models[2].default_effort, None);
    assert!(models[1].efforts.is_empty() && models[3].efforts.is_empty(), "a name alone can't supply the levels");
    let mut options = opts(store.clone(), fetch.clone());
    options.env = Some([("OPENCODE_API_KEY".into(), "oc-env-key".into())].into());
    let models = list_models(ProviderId::parse("opencode").unwrap(), options).await.unwrap();
    assert_eq!(models.iter().map(|m| m.model.as_str()).collect::<Vec<_>>(), ["claude-sonnet-5-5", "kimi-k2.6"]);
    let mut options = opts(store.clone(), fetch.clone());
    options.env = Some([("ANTHROPIC_API_KEY".into(), "sk-ant-env-1111".into())].into());
    list_models(ProviderId::parse("anthropic").unwrap(), options).await.unwrap();
    assert_eq!(seen.borrow().last().unwrap().1["x-api-key"], "sk-ant-saved-0000");
    store.update_with("anthropic", |_| async { Ok(None) }).await.unwrap();
    let mut options = opts(store, fetch);
    options.env = Some([("ANTHROPIC_API_KEY".into(), "sk-ant-env-1111".into())].into());
    assert!(list_models(ProviderId::parse("anthropic").unwrap(), options).await.is_err());
    assert_eq!(seen.borrow().last().unwrap().1["x-api-key"], "sk-ant-env-1111");
}
#[tokio::test]
async fn keys_are_checked_before_saving_and_transport_failure_is_not_rejection() {
    let (fetch, _) = server(|_, headers| {
        Ok(if headers["x-api-key"] == "good-key-123" {
            Response::json_response(200, json!({"data":[]}))
        } else {
            Response::json_response(401, json!({}))
        })
    });
    assert_eq!(
        check_api_key(ProviderId::parse("anthropic").unwrap(), "good-key-123", Transport { fetch: Some(fetch.clone()), signal: None })
            .await,
        ApiKeyCheck::Ok
    );
    assert_eq!(
        check_api_key(ProviderId::parse("anthropic").unwrap(), "bad-key-456", Transport { fetch: Some(fetch), signal: None }).await,
        ApiKeyCheck::Refused
    );
    let (fetch, _) = server(|_, _| Err(LanguageModelError::other("fetch failed")));
    assert_eq!(
        check_api_key(ProviderId::parse("anthropic").unwrap(), "good-key-123", Transport { fetch: Some(fetch), signal: None }).await,
        ApiKeyCheck::Unreachable
    );
    let (fetch, _) = server(|_, _| Ok(Response::json_response(500, json!({}))));
    assert_eq!(
        check_api_key(ProviderId::parse("anthropic").unwrap(), "good-key-123", Transport { fetch: Some(fetch), signal: None }).await,
        ApiKeyCheck::Unreachable
    );
}
#[tokio::test]
async fn catalogs_handle_malformed_rows_and_bound_names_using_js_string_lengths() {
    let (_dir, store) = store();
    store
        .update_with("openai-codex", |_| async {
            Ok(Some(Credential::Oauth(OAuthCredential {
                access: "access".into(),
                refresh: "refresh".into(),
                account_id: "account".into(),
                expires: now_ms() as f64 + 86400000.,
            })))
        })
        .await
        .unwrap();
    let (fetch, _) = server(|_, _| {
        Ok(Response::json_response(
            200,
            json!({"models":[null,[],5,{"slug":1},{"slug":"last"},{"slug":"first","priority":" -1 ","display_name":format!("  {}  ","😀".repeat(31)),"description":"  description  "},{"slug":"middle","priority":"0x10"}]}),
        ))
    });
    let models = list_models(ProviderId::parse("openai-codex").unwrap(), opts(store, fetch)).await.unwrap();
    assert_eq!(models.iter().map(|m| m.model.as_str()).collect::<Vec<_>>(), ["first", "middle", "last"]);
    assert_eq!(models[0].name, "😀".repeat(30));
    assert_eq!(models[0].description.as_deref(), Some("description"));
    let (fetch, _) = server(|_, _| Ok(Response::json_response(200, Value::Null)));
    assert_eq!(
        check_api_key(ProviderId::parse("openai").unwrap(), "key", Transport { fetch: Some(fetch), signal: None }).await,
        ApiKeyCheck::Ok
    );
}
#[test]
fn a_model_list_kept_before_kumi_knew_more_facts_reads_back_and_a_new_one_round_trips() {
    // As the last release wrote one: its new facts are unknown, not wrong.
    let old: kumi_ai::providers::models::ModelInfo = serde_json::from_value(json!({"id":"openai-codex/gpt-6-luna","provider":"openai-codex","model":"gpt-6-luna","name":"GPT-6 Luna","description":"Fast","efforts":[{"effort":"low","description":"Quick"},{"effort":"medium"}],"defaultEffort":"low","serviceTiers":[{"id":"priority","name":"Fast"}]})).unwrap();
    assert_eq!((old.tools, old.reasoning, old.facts_from, old.inputs.len(), old.labels.len()), (None, None, None, 0, 0));
    let mut new = old.clone();
    new.efforts.insert(0, kumi_ai::providers::models::EffortInfo { effort: Effort::None, description: None });
    new.inputs = vec![kumi_ai::providers::models::Input::Image, kumi_ai::providers::models::Input::Pdf];
    new.format = Some(kumi_ai::providers::Format::Messages);
    new.facts_from = Some(kumi_ai::providers::models::FactsFrom::Catalog);
    new.cost = Some(kumi_ai::providers::models::Cost { input: Some(1.25), output: Some(10.), cache_read: None, cache_write: None });
    let value = serde_json::to_value(&new).unwrap();
    assert_eq!(value["efforts"][0], json!({"effort":"none"}));
    assert_eq!(
        (&value["inputs"], &value["format"], &value["factsFrom"]),
        (&json!(["image", "pdf"]), &json!("anthropic"), &json!("catalog"))
    );
    assert_eq!(serde_json::from_value::<kumi_ai::providers::models::ModelInfo>(value).unwrap(), new);
}
