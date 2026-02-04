use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// --- Session Types ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionMode {
    Record,
    Replay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Openai,
    Anthropic,
}

impl Provider {
    pub fn upstream_url(&self) -> &'static str {
        match self {
            Self::Openai => "https://api.openai.com",
            Self::Anthropic => "https://api.anthropic.com",
        }
    }

    #[allow(dead_code)]
    pub fn auth_header_name(&self) -> &'static str {
        match self {
            Self::Openai => "authorization",
            Self::Anthropic => "x-api-key",
        }
    }
}

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Openai => write!(f, "openai"),
            Self::Anthropic => write!(f, "anthropic"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub api_key: String,
    pub mode: SessionMode,
    pub provider: Provider,
    #[serde(default)]
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    pub api_key: String,
    pub mode: SessionMode,
    pub provider: Provider,
    #[serde(default)]
    pub description: Option<String>,
    pub recordings_count: usize,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Session {
    pub fn new(name: String, mode: SessionMode, provider: Provider, description: Option<String>) -> Self {
        let id = Uuid::new_v4().to_string();
        let api_key = format!("mlm_{}", Uuid::new_v4().to_string().replace('-', ""));
        let now = Utc::now();
        Self {
            id,
            name,
            api_key,
            mode,
            provider,
            description,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn to_info(&self, recordings_count: usize) -> SessionInfo {
        SessionInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            api_key: self.api_key.clone(),
            mode: self.mode,
            provider: self.provider,
            description: self.description.clone(),
            recordings_count,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

// --- Recording Types ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recording {
    pub hash: String,
    pub provider: Provider,
    pub timestamp: DateTime<Utc>,
    pub request: RecordedRequest,
    pub response: RecordedResponse,
    pub streamed: bool,
    #[serde(default)]
    pub stream_events: Vec<StreamEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: serde_json::Map<String, serde_json::Value>,
    pub body: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedResponse {
    pub status: u16,
    pub headers: serde_json::Map<String, serde_json::Value>,
    pub body: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamEvent {
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingSummary {
    pub hash: String,
    pub provider: Provider,
    pub timestamp: DateTime<Utc>,
    pub streamed: bool,
    pub model: Option<String>,
}

impl Recording {
    pub fn to_summary(&self) -> RecordingSummary {
        let model = self.request.body.get("model")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        RecordingSummary {
            hash: self.hash.clone(),
            provider: self.provider,
            timestamp: self.timestamp,
            streamed: self.streamed,
            model,
        }
    }
}

// --- API Request Types ---

#[derive(Debug, Deserialize)]
pub struct CreateSessionRequest {
    pub name: String,
    #[serde(default = "default_record_mode")]
    pub mode: SessionMode,
    #[serde(default = "default_openai_provider")]
    pub provider: Provider,
    #[serde(default)]
    pub description: Option<String>,
}

fn default_record_mode() -> SessionMode {
    SessionMode::Record
}

fn default_openai_provider() -> Provider {
    Provider::Openai
}

#[derive(Debug, Deserialize)]
pub struct SetModeRequest {
    pub mode: SessionMode,
}

#[derive(Debug, Deserialize)]
pub struct UpdateRecordingRequest {
    pub response_body: serde_json::Value,
    #[serde(default)]
    pub response_headers: Option<serde_json::Map<String, serde_json::Value>>,
}

// --- Health Types ---

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: String,
    pub service: String,
    pub version: String,
    pub sessions_count: usize,
    pub openai_configured: bool,
    pub anthropic_configured: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_new() {
        let session = Session::new(
            "test".into(),
            SessionMode::Record,
            Provider::Openai,
            None,
        );
        assert!(session.api_key.starts_with("mlm_"));
        assert_eq!(session.name, "test");
        assert_eq!(session.mode, SessionMode::Record);
        assert_eq!(session.provider, Provider::Openai);
    }

    #[test]
    fn test_session_to_info() {
        let session = Session::new("test".into(), SessionMode::Record, Provider::Openai, None);
        let info = session.to_info(5);
        assert_eq!(info.recordings_count, 5);
        assert_eq!(info.id, session.id);
    }

    #[test]
    fn test_provider_urls() {
        assert_eq!(Provider::Openai.upstream_url(), "https://api.openai.com");
        assert_eq!(Provider::Anthropic.upstream_url(), "https://api.anthropic.com");
    }

    #[test]
    fn test_provider_auth_headers() {
        assert_eq!(Provider::Openai.auth_header_name(), "authorization");
        assert_eq!(Provider::Anthropic.auth_header_name(), "x-api-key");
    }

    #[test]
    fn test_recording_summary() {
        let recording = Recording {
            hash: "abc123".into(),
            provider: Provider::Openai,
            timestamp: Utc::now(),
            request: RecordedRequest {
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                headers: serde_json::Map::new(),
                body: serde_json::json!({"model": "gpt-4"}),
            },
            response: RecordedResponse {
                status: 200,
                headers: serde_json::Map::new(),
                body: serde_json::json!({}),
            },
            streamed: false,
            stream_events: vec![],
        };
        let summary = recording.to_summary();
        assert_eq!(summary.hash, "abc123");
        assert_eq!(summary.model, Some("gpt-4".into()));
        assert!(!summary.streamed);
    }

    #[test]
    fn test_session_mode_serde() {
        let json = serde_json::to_string(&SessionMode::Record).unwrap();
        assert_eq!(json, "\"record\"");
        let mode: SessionMode = serde_json::from_str("\"replay\"").unwrap();
        assert_eq!(mode, SessionMode::Replay);
    }

    #[test]
    fn test_provider_serde() {
        let json = serde_json::to_string(&Provider::Anthropic).unwrap();
        assert_eq!(json, "\"anthropic\"");
        let provider: Provider = serde_json::from_str("\"openai\"").unwrap();
        assert_eq!(provider, Provider::Openai);
    }
}
