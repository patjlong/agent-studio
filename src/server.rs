use crate::store::{JobSpec, Store, now};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub client: String,
    pub worker: String,
    pub observer: String,
}
#[derive(Clone)]
struct App {
    db: Arc<Mutex<Store>>,
    tokens: Tokens,
    ui: PathBuf,
    vault_receipt: PathBuf,
}
type ApiResult = std::result::Result<Json<Value>, ApiError>;
struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        Self(StatusCode::CONFLICT, e.to_string())
    }
}
fn auth(headers: &HeaderMap, expected: &str) -> std::result::Result<(), ApiError> {
    let got = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    let a = Sha256::digest(got.as_bytes());
    let b = Sha256::digest(expected.as_bytes());
    if a.iter().zip(b.iter()).fold(0u8, |v, (a, b)| v | (a ^ b)) == 0 && !got.is_empty() {
        Ok(())
    } else {
        Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Authentication required".into(),
        ))
    }
}
async fn home(State(a): State<App>) -> Html<String> {
    Html(std::fs::read_to_string(a.ui).unwrap_or_else(|_| "Dashboard unavailable".into()))
}
async fn health() -> Json<Value> {
    Json(json!({"ok":true,"service":"hybrid","version":env!("CARGO_PKG_VERSION")}))
}
async fn status(State(a): State<App>, h: HeaderMap) -> ApiResult {
    auth(&h, &a.tokens.client).or_else(|_| auth(&h, &a.tokens.observer))?;
    Ok(Json(a.db.lock().unwrap().snapshot()?))
}
async fn submit(State(a): State<App>, h: HeaderMap, Json(spec): Json<JobSpec>) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    if spec.runtime == "improve" || spec.key.starts_with("improve:") {
        return Err(ApiError(StatusCode::FORBIDDEN,"Use feedback for improvement proposals; its budget cannot be bypassed by submitting a job".into()));
    }
    Ok(Json(
        serde_json::to_value(a.db.lock().unwrap().submit(spec)?).unwrap(),
    ))
}
async fn job(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> ApiResult {
    auth(&h, &a.tokens.client).or_else(|_| auth(&h, &a.tokens.observer))?;
    let mut j = a.db.lock().unwrap().get(&id)?;
    j.lease = None;
    Ok(Json(serde_json::to_value(j).unwrap()))
}
async fn cancel(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(
        serde_json::to_value(a.db.lock().unwrap().cancel(&id)?).unwrap(),
    ))
}
#[derive(Deserialize)]
struct Claim {
    worker: String,
    node: String,
    runtimes: Vec<String>,
    resource: String,
}
async fn claim(State(a): State<App>, h: HeaderMap, Json(c): Json<Claim>) -> ApiResult {
    auth(&h, &a.tokens.worker)?;
    Ok(Json(
        json!({"job":a.db.lock().unwrap().claim(&c.worker,&c.node,&c.runtimes,&c.resource,now())?}),
    ))
}
#[derive(Deserialize)]
struct Beat {
    id: String,
    lease: String,
}
async fn beat(State(a): State<App>, h: HeaderMap, Json(c): Json<Beat>) -> ApiResult {
    auth(&h, &a.tokens.worker)?;
    Ok(Json(
        json!({"active":a.db.lock().unwrap().heartbeat(&c.id,&c.lease,now())?}),
    ))
}
#[derive(Deserialize)]
struct Finish {
    id: String,
    lease: String,
    output: String,
    error: Option<String>,
}
async fn finish(State(a): State<App>, h: HeaderMap, Json(c): Json<Finish>) -> ApiResult {
    auth(&h, &a.tokens.worker)?;
    let db = a.db.lock().unwrap();
    db.finish(&c.id, &c.lease, &c.output, c.error.as_deref(), now())?;
    // The raw receipt is already durable. Reconciliation failures must not cause a replay.
    if let Err(error) = db.studio_reconcile() {
        eprintln!("Studio reconciliation needs inspection: {error}");
    }
    Ok(Json(json!({"recorded":true})))
}
#[derive(Deserialize)]
struct Feedback {
    source: String,
    text: String,
}
async fn feedback(State(a): State<App>, h: HeaderMap, Json(c): Json<Feedback>) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().feedback(&c.source, &c.text)?))
}
async fn studio_snapshot(State(a): State<App>, h: HeaderMap) -> ApiResult {
    auth(&h, &a.tokens.client).or_else(|_| auth(&h, &a.tokens.observer))?;
    let mut snapshot = a.db.lock().unwrap().studio_snapshot()?;
    snapshot["vault_status"] = vault_status(&a.vault_receipt);
    Ok(Json(snapshot))
}

fn vault_status(path: &std::path::Path) -> Value {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return json!({"reporting_node":"coordinator","state":"not-yet-reported","label":"Vault bridge has not yet reported to this coordinator."});
        }
        Err(_) => {
            return json!({"reporting_node":"coordinator","state":"unavailable","label":"Vault bridge receipt could not be read."});
        }
    };
    let reported_at = file
        .metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs());
    let mut bytes = Vec::new();
    let read = file.take(131073).read_to_end(&mut bytes);
    let receipt = if read.is_ok() && bytes.len() <= 131072 {
        serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(Value::is_object)
    } else {
        None
    };
    match receipt {
        Some(receipt) => {
            json!({"reporting_node":"coordinator","state":"reported","reported_at":reported_at,"receipt":receipt})
        }
        None => {
            json!({"reporting_node":"coordinator","state":"unavailable","label":"Vault bridge receipt is not valid bounded JSON metadata."})
        }
    }
}
async fn studio_save(
    State(a): State<App>,
    h: HeaderMap,
    Path(kind): Path<String>,
    Json(value): Json<Value>,
) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().studio_save(&kind, value)?))
}
async fn studio_catalog(State(a): State<App>, h: HeaderMap, Json(value): Json<Value>) -> ApiResult {
    auth(&h, &a.tokens.worker)?;
    Ok(Json(a.db.lock().unwrap().studio_catalog(&value)?))
}
async fn studio_start(State(a): State<App>, h: HeaderMap, Json(value): Json<Value>) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().studio_start_run(&value)?))
}
async fn studio_run(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> ApiResult {
    auth(&h, &a.tokens.client).or_else(|_| auth(&h, &a.tokens.observer))?;
    Ok(Json(a.db.lock().unwrap().studio_run(&id)?))
}
async fn studio_decision(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(value): Json<Value>,
) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().studio_decision(&id, &value)?))
}
async fn studio_handoff(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(value): Json<Value>,
) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().studio_handoff(&id, &value)?))
}
async fn studio_message(State(a): State<App>, h: HeaderMap, Json(value): Json<Value>) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().studio_message(&value)?))
}
async fn chat_turn(State(a): State<App>, h: HeaderMap, Json(value): Json<Value>) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().chat_submit(&value)?))
}
async fn chat_detail(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> ApiResult {
    auth(&h, &a.tokens.client).or_else(|_| auth(&h, &a.tokens.observer))?;
    Ok(Json(a.db.lock().unwrap().chat_detail(&id)?))
}
async fn chat_receipt(State(a): State<App>, h: HeaderMap, Path(key): Path<String>) -> ApiResult {
    auth(&h, &a.tokens.client).or_else(|_| auth(&h, &a.tokens.observer))?;
    let receipt = a.db.lock().unwrap().chat_receipt(&key)?;
    receipt.map(Json).ok_or_else(|| {
        ApiError(
            StatusCode::NOT_FOUND,
            "No durable conversation receipt for this action key".into(),
        )
    })
}
async fn chat_cancel(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(value): Json<Value>,
) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(a.db.lock().unwrap().chat_cancel(&id, &value)?))
}
async fn studio_memory_ack(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(value): Json<Value>,
) -> ApiResult {
    auth(&h, &a.tokens.worker)?;
    Ok(Json(a.db.lock().unwrap().studio_memory_ack(&id, &value)?))
}
async fn studio_apply_proposal(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(value): Json<Value>,
) -> ApiResult {
    auth(&h, &a.tokens.client)?;
    Ok(Json(
        a.db.lock().unwrap().studio_apply_proposal(&id, &value)?,
    ))
}
pub async fn run(state: PathBuf, port: u16, ui: PathBuf, auto_improve: bool) -> Result<()> {
    std::fs::create_dir_all(&state)?;
    let path = state.join("tokens.json");
    let tokens: Tokens = if path.exists() {
        let mut value: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        if value.get("observer").is_none() {
            value["observer"] = json!(format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ));
            let migration = state.join("tokens.migration.json");
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            use std::io::Write;
            let mut f = options.open(&migration)?;
            f.write_all(&serde_json::to_vec_pretty(&value)?)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(migration, &path)?;
        }
        serde_json::from_value(value)?
    } else {
        let t = Tokens {
            client: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
            worker: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
            observer: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
        };
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        use std::io::Write;
        let mut f = options.open(path)?;
        f.write_all(&serde_json::to_vec_pretty(&t)?)?;
        f.sync_all()?;
        t
    };
    anyhow::ensure!(
        tokens.client.len() >= 32
            && tokens.worker.len() >= 32
            && tokens.observer.len() >= 32
            && tokens.client != tokens.worker
            && tokens.client != tokens.observer
            && tokens.worker != tokens.observer,
        "invalid credential roles"
    );
    let mut store = Store::open(&state.join("hybrid.db"))?;
    store.auto_improve = auto_improve;
    let a = App {
        db: Arc::new(Mutex::new(store)),
        tokens,
        ui,
        vault_receipt: state.join("vault-bridge-receipt.json"),
    };
    let reconcile_db = a.db.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            interval.tick().await;
            if let Err(error) = reconcile_db.lock().unwrap().studio_reconcile() {
                eprintln!("Studio reconciliation needs inspection: {error}");
            }
        }
    });
    let app = routes(a);
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    println!(
        "Hybrid listening on http://127.0.0.1:{port}; credentials remain in the private state directory"
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

fn routes(a: App) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/health", get(health))
        .route("/api/status", get(status))
        .route("/api/jobs", post(submit))
        .route("/api/jobs/{id}", get(job))
        .route("/api/jobs/{id}/cancel", post(cancel))
        .route("/api/claim", post(claim))
        .route("/api/heartbeat", post(beat))
        .route("/api/finish", post(finish))
        .route("/api/feedback", post(feedback))
        .route("/api/studio", get(studio_snapshot))
        .route("/api/studio/catalog", post(studio_catalog))
        .route("/api/studio/runs", post(studio_start))
        .route("/api/studio/runs/{id}", get(studio_run))
        .route("/api/studio/runs/{id}/decision", post(studio_decision))
        .route("/api/studio/runs/{id}/handoff", post(studio_handoff))
        .route("/api/studio/messages", post(studio_message))
        .route("/api/studio/chats/turns", post(chat_turn))
        .route("/api/studio/chats/receipts/{key}", get(chat_receipt))
        .route("/api/studio/chats/{id}", get(chat_detail))
        .route("/api/studio/chats/{id}/cancel", post(chat_cancel))
        .route("/api/studio/memory/{id}/ack", post(studio_memory_ack))
        .route(
            "/api/studio/proposals/{id}/apply",
            post(studio_apply_proposal),
        )
        .route("/api/studio/{kind}", post(studio_save))
        .layer(DefaultBodyLimit::max(524288))
        .with_state(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_are_role_specific() {
        let mut h = HeaderMap::new();
        h.insert("authorization", "Bearer worker-secret".parse().unwrap());
        assert!(auth(&h, "worker-secret").is_ok());
        assert!(auth(&h, "client-secret").is_err());
        assert!(auth(&HeaderMap::new(), "").is_err());
    }

    #[tokio::test]
    async fn chat_receipt_inspection_is_authenticated_read_only_and_supports_encoded_keys() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        store.studio_catalog(&json!({"source":"chat-http","models":[{"id":"chat-http-model","label":"Fixture","model":"fixture","provider":"fixture","runtime":"hermes","node":"fixture","harness":"hermes","availability":"listed"}],"tools":[]})).unwrap();
        let mut agent = store.studio_entity("agents", "core-architect").unwrap();
        agent["model_ref"] = json!("chat-http-model");
        store.studio_save("agents", agent).unwrap();
        let database = Arc::new(Mutex::new(store));
        let app = routes(App {
            db: database.clone(),
            tokens: Tokens {
                client: "chat-client".into(),
                worker: "chat-worker".into(),
                observer: "chat-observer".into(),
            },
            ui: PathBuf::from("no-ui"),
            vault_receipt: PathBuf::from("no-vault-receipt"),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async {
            axum::serve(listener, app).await.unwrap();
        });
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let payload = json!({"key":"inspect:key/?# ü","conversation_id":null,"expected_revision":0,"agent_ids":["core-architect"],"text":"Hello\nComplete exact text."});
        let created: Value = client
            .post(format!("{base}/api/studio/chats/turns"))
            .bearer_auth("chat-client")
            .json(&payload)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let before = database.lock().unwrap().studio_snapshot().unwrap();
        let mut url = reqwest::Url::parse(&format!("{base}/api/studio/chats/receipts/")).unwrap();
        url.path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .push(payload["key"].as_str().unwrap());
        for token in ["chat-client", "chat-observer"] {
            let receipt: Value = client
                .get(url.clone())
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(receipt, created);
            let detail: Value = client
                .get(format!(
                    "{base}/api/studio/chats/{}",
                    created["id"].as_str().unwrap()
                ))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(detail["turns"], created["turns"]);
        }
        for path in [
            url.to_string(),
            format!(
                "{base}/api/studio/chats/{}",
                created["id"].as_str().unwrap()
            ),
        ] {
            assert_eq!(
                client.get(&path).send().await.unwrap().status(),
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                client
                    .get(&path)
                    .bearer_auth("chat-worker")
                    .send()
                    .await
                    .unwrap()
                    .status(),
                StatusCode::UNAUTHORIZED
            );
        }
        assert_eq!(
            client
                .get(format!("{base}/api/studio/chats/receipts/missing"))
                .bearer_auth("chat-observer")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(database.lock().unwrap().studio_snapshot().unwrap(), before);
        assert_eq!(database.lock().unwrap().jobs().unwrap().len(), 1);
        server.abort();
    }

    #[tokio::test]
    async fn studio_http_roles_and_read_only_snapshot() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let database = Arc::new(Mutex::new(store));
        let before = database.lock().unwrap().studio_snapshot().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let receipt_path = directory.path().join("vault-bridge-receipt.json");
        let app = routes(App {
            db: database.clone(),
            tokens: Tokens {
                client: "fixture-client".into(),
                worker: "fixture-worker".into(),
                observer: "fixture-observer".into(),
            },
            ui: PathBuf::from("no-fixture-ui"),
            vault_receipt: receipt_path.clone(),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async {
            axum::serve(listener, app).await.unwrap();
        });
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let mut read: Value = client
            .get(format!("{base}/api/studio"))
            .bearer_auth("fixture-observer")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let status = read
            .as_object_mut()
            .unwrap()
            .remove("vault_status")
            .unwrap();
        assert_eq!(status["state"], "not-yet-reported");
        assert!(
            status["label"]
                .as_str()
                .unwrap()
                .contains("not yet reported")
        );
        assert!(!receipt_path.exists());
        assert_eq!(read, before);
        let receipt = json!({"sync":{"state":"synchronized","head":"fixture-commit"},"mirrored":[],"errors":[]});
        std::fs::write(&receipt_path, serde_json::to_vec(&receipt).unwrap()).unwrap();
        let unauthorized = client
            .get(format!("{base}/api/studio"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
        let mut reported: Value = client
            .get(format!("{base}/api/studio"))
            .bearer_auth("fixture-observer")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let status = reported
            .as_object_mut()
            .unwrap()
            .remove("vault_status")
            .unwrap();
        assert_eq!(status["state"], "reported");
        assert_eq!(status["reporting_node"], "coordinator");
        assert_eq!(status["receipt"], receipt);
        assert_eq!(reported, before);
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&receipt_path).unwrap()).unwrap(),
            receipt
        );
        for route in [
            "agents",
            "teams",
            "skills",
            "panels",
            "runs",
            "messages",
            "chats/turns",
            "chats/unknown/cancel",
            "catalog",
            "runs/unknown/decision",
            "runs/unknown/handoff",
            "proposals/unknown/apply",
            "memory/unknown/ack",
        ] {
            let response = client
                .post(format!("{base}/api/studio/{route}"))
                .bearer_auth("fixture-observer")
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "observer mutation: {route}"
            );
        }
        for route in [
            "agents",
            "teams",
            "skills",
            "panels",
            "runs",
            "messages",
            "chats/turns",
            "chats/unknown/cancel",
            "runs/unknown/decision",
            "runs/unknown/handoff",
            "proposals/unknown/apply",
        ] {
            let response = client
                .post(format!("{base}/api/studio/{route}"))
                .bearer_auth("fixture-worker")
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "worker mutation: {route}"
            );
        }
        for route in ["catalog", "memory/unknown/ack"] {
            let response = client
                .post(format!("{base}/api/studio/{route}"))
                .bearer_auth("fixture-client")
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "client worker route: {route}"
            );
        }
        let team = json!({"id":"api-draft","name":"API draft","purpose":"Start a team design","owner_id":"human:operator","agent_ids":[],"stages":[],"revision":0});
        let saved = client
            .post(format!("{base}/api/studio/teams"))
            .bearer_auth("fixture-client")
            .json(&team)
            .send()
            .await
            .unwrap();
        assert_eq!(saved.status(), StatusCode::OK);
        let stale = client
            .post(format!("{base}/api/studio/teams"))
            .bearer_auth("fixture-client")
            .json(&team)
            .send()
            .await
            .unwrap();
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        let error: Value = stale.json().await.unwrap();
        assert!(error["error"].as_str().unwrap().contains("stale revision"));
        let catalog = client
            .post(format!("{base}/api/studio/catalog"))
            .bearer_auth("fixture-worker")
            .json(&json!({"source":"fixture","models":[],"tools":[]}))
            .send()
            .await
            .unwrap();
        assert_eq!(catalog.status(), StatusCode::OK);
        server.abort();
    }

    #[test]
    fn vault_receipt_is_bounded_and_invalid_data_is_explicit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("vault-bridge-receipt.json");
        std::fs::write(&path, b"not JSON").unwrap();
        assert_eq!(vault_status(&path)["state"], "unavailable");
        std::fs::write(
            &path,
            serde_json::to_vec(&json!({"oversized":"x".repeat(131072)})).unwrap(),
        )
        .unwrap();
        assert_eq!(vault_status(&path)["state"], "unavailable");
    }
}
