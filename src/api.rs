use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};

use crate::error::{ApiError, ApiResponse};
use crate::proxy::handle_proxy_request;
use crate::state::AppState;
use crate::types::*;

pub fn create_router(state: Arc<AppState>) -> Router {
    Router::new()
        // Info
        .route("/", get(index_page))
        .route("/health", get(health))
        // Session management
        .route("/sessions", post(create_session))
        .route("/sessions", get(list_sessions))
        .route("/sessions/{id}", get(get_session))
        .route("/sessions/{id}/mode", post(set_session_mode))
        .route("/sessions/{id}", delete(delete_session))
        // Recordings management
        .route("/sessions/{id}/recordings", get(list_recordings))
        .route(
            "/sessions/{id}/recordings/{hash}",
            get(get_recording),
        )
        .route(
            "/sessions/{id}/recordings/{hash}",
            put(update_recording),
        )
        // LLM proxy endpoints
        .route("/v1/chat/completions", post(openai_proxy))
        .route("/v1/messages", post(anthropic_proxy))
        .with_state(state)
}

// --- Health & Info ---

async fn health(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(ApiResponse::success(state.health()))
}

async fn index_page(State(state): State<Arc<AppState>>) -> Html<String> {
    let health = state.health();
    Html(format!(
        r#"<!DOCTYPE html>
<html>
<head>
    <title>Mock LLM Service</title>
    <style>
        body {{ font-family: monospace; background: #0a0a0a; color: #e0e0e0; padding: 2rem; max-width: 800px; margin: 0 auto; }}
        h1 {{ color: #00ff88; }}
        .status {{ color: #00ff88; }}
        a {{ color: #66aaff; }}
        pre {{ background: #1a1a1a; padding: 1rem; border-radius: 4px; overflow-x: auto; }}
        .section {{ margin: 1.5rem 0; }}
    </style>
</head>
<body>
    <h1>Mock LLM Service</h1>
    <p>Record/replay LLM proxy for reproducible agent testing</p>

    <div class="section">
        <h2>Status</h2>
        <p>Service: <span class="status">{}</span></p>
        <p>Version: {}</p>
        <p>Sessions: {}</p>
        <p>OpenAI configured: {}</p>
        <p>Anthropic configured: {}</p>
    </div>

    <div class="section">
        <h2>Quick Start</h2>
        <pre>
# 1. Create a session
curl -X POST http://localhost:{}/sessions \
  -H "Content-Type: application/json" \
  -d '{{"name": "my-test", "mode": "record", "provider": "openai"}}'

# 2. Use the returned API key in your agent config
# 3. Point your agent at http://localhost:{}/v1/chat/completions
# 4. Switch to replay mode for deterministic testing
        </pre>
    </div>

    <div class="section">
        <h2>Endpoints</h2>
        <p><b>Session Management:</b></p>
        <pre>
POST   /sessions              - Create session
GET    /sessions              - List sessions
GET    /sessions/:id          - Get session
POST   /sessions/:id/mode     - Switch mode
DELETE /sessions/:id          - Delete session
        </pre>

        <p><b>LLM Proxy:</b></p>
        <pre>
POST   /v1/chat/completions   - OpenAI-compatible
POST   /v1/messages            - Anthropic-compatible
        </pre>

        <p><b>Recordings:</b></p>
        <pre>
GET    /sessions/:id/recordings        - List recordings
GET    /sessions/:id/recordings/:hash  - View recording
PUT    /sessions/:id/recordings/:hash  - Edit recording
        </pre>
    </div>
</body>
</html>"#,
        health.status,
        health.version,
        health.sessions_count,
        health.openai_configured,
        health.anthropic_configured,
        state.config.port,
        state.config.port,
    ))
}

// --- Session Management ---

async fn create_session(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateSessionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if req.name.is_empty() {
        return Err(ApiError::BadRequest("Session name cannot be empty".into()));
    }
    if req.name.len() > 100 {
        return Err(ApiError::BadRequest(
            "Session name must be 100 characters or less".into(),
        ));
    }

    let info = state
        .create_session(req.name, req.mode, req.provider, req.description)
        .await?;

    Ok((StatusCode::CREATED, Json(ApiResponse::success(info))))
}

async fn list_sessions(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let sessions = state.list_sessions().await?;
    Ok(Json(ApiResponse::success(sessions)))
}

async fn get_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let info = state.get_session(&id).await?;
    Ok(Json(ApiResponse::success(info)))
}

async fn set_session_mode(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<SetModeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let info = state.set_session_mode(&id, req.mode).await?;
    Ok(Json(ApiResponse::success(info)))
}

async fn delete_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    state.delete_session(&id).await?;
    Ok(Json(ApiResponse::<()>::success(())))
}

// --- Recordings ---

async fn list_recordings(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    // Verify session exists
    state.get_session(&id).await?;

    let recordings = state.storage.list_recordings(&id).await?;
    let summaries: Vec<_> = recordings.iter().map(|r| r.to_summary()).collect();
    Ok(Json(ApiResponse::success(summaries)))
}

async fn get_recording(
    State(state): State<Arc<AppState>>,
    Path((id, hash)): Path<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    state.get_session(&id).await?;
    let recording = state.storage.load_recording(&id, &hash).await?;
    Ok(Json(ApiResponse::success(recording)))
}

async fn update_recording(
    State(state): State<Arc<AppState>>,
    Path((id, hash)): Path<(String, String)>,
    Json(req): Json<UpdateRecordingRequest>,
) -> Result<impl IntoResponse, ApiError> {
    state.get_session(&id).await?;
    let recording = state
        .storage
        .update_recording(&id, &hash, req.response_body, req.response_headers)
        .await?;
    Ok(Json(ApiResponse::success(recording)))
}

// --- LLM Proxy ---

async fn openai_proxy(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    handle_proxy_request(state, headers, "/v1/chat/completions", body, Provider::Openai).await
}

async fn anthropic_proxy(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    handle_proxy_request(state, headers, "/v1/messages", body, Provider::Anthropic).await
}
