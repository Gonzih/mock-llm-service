use std::sync::Arc;

use dashmap::DashMap;
use tokio::time::Instant;
use tracing::info;

use crate::config::Config;
use crate::error::{ApiError, ApiResult};
use crate::storage::Storage;
use crate::types::*;

pub struct AppState {
    /// Sessions indexed by session ID
    pub sessions: DashMap<String, Session>,
    /// API key -> session ID mapping
    pub api_key_index: DashMap<String, String>,
    /// Filesystem storage
    pub storage: Storage,
    /// Configuration
    pub config: Config,
    /// HTTP client for proxying
    pub http_client: reqwest::Client,
    /// Start time (for uptime tracking)
    #[allow(dead_code)]
    pub start_time: Instant,
}

impl AppState {
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            sessions: DashMap::new(),
            api_key_index: DashMap::new(),
            storage: Storage::new(config.clone()),
            config,
            http_client: reqwest::Client::new(),
            start_time: Instant::now(),
        })
    }

    /// Load all sessions from disk into memory
    pub async fn load_from_disk(&self) -> anyhow::Result<usize> {
        let sessions = self.storage.load_all_sessions().await
            .map_err(|e| anyhow::anyhow!("Failed to load sessions: {}", e))?;
        let count = sessions.len();
        for session in sessions {
            self.api_key_index
                .insert(session.api_key.clone(), session.id.clone());
            self.sessions.insert(session.id.clone(), session);
        }
        info!(count, "Loaded sessions from disk");
        Ok(count)
    }

    // --- Session operations ---

    pub async fn create_session(
        &self,
        name: String,
        mode: SessionMode,
        provider: Provider,
        description: Option<String>,
    ) -> ApiResult<SessionInfo> {
        let session = Session::new(name, mode, provider, description);

        self.storage.create_session(&session).await?;

        let info = session.to_info(0);
        self.api_key_index
            .insert(session.api_key.clone(), session.id.clone());
        self.sessions.insert(session.id.clone(), session);

        Ok(info)
    }

    pub async fn get_session(&self, session_id: &str) -> ApiResult<SessionInfo> {
        let session = self
            .sessions
            .get(session_id)
            .ok_or_else(|| ApiError::NotFound(format!("Session {}", session_id)))?;
        let count = self.storage.count_recordings(session_id).await;
        Ok(session.to_info(count))
    }

    pub async fn list_sessions(&self) -> ApiResult<Vec<SessionInfo>> {
        let mut result = Vec::new();
        for entry in self.sessions.iter() {
            let session = entry.value();
            let count = self.storage.count_recordings(&session.id).await;
            result.push(session.to_info(count));
        }
        result.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(result)
    }

    pub async fn set_session_mode(
        &self,
        session_id: &str,
        mode: SessionMode,
    ) -> ApiResult<SessionInfo> {
        let mut session = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| ApiError::NotFound(format!("Session {}", session_id)))?;

        session.mode = mode;
        session.updated_at = chrono::Utc::now();

        self.storage.save_session(&session).await?;

        let count = self.storage.count_recordings(session_id).await;
        Ok(session.to_info(count))
    }

    pub async fn delete_session(&self, session_id: &str) -> ApiResult<()> {
        let session = self
            .sessions
            .remove(session_id)
            .ok_or_else(|| ApiError::NotFound(format!("Session {}", session_id)))?;

        self.api_key_index.remove(&session.1.api_key);
        self.storage.delete_session(session_id).await?;
        Ok(())
    }

    // --- Session lookup by API key ---

    pub fn resolve_session_by_api_key(&self, api_key: &str) -> ApiResult<Session> {
        let session_id = self
            .api_key_index
            .get(api_key)
            .ok_or(ApiError::Unauthorized)?;
        let session = self
            .sessions
            .get(session_id.value())
            .ok_or(ApiError::Unauthorized)?;
        Ok(session.clone())
    }

    // --- Provider API key ---

    pub fn get_real_api_key(&self, provider: &Provider) -> ApiResult<String> {
        match provider {
            Provider::Openai => self
                .config
                .openai_api_key
                .clone()
                .ok_or_else(|| ApiError::ProviderNotConfigured("OpenAI".into())),
            Provider::Anthropic => self
                .config
                .anthropic_api_key
                .clone()
                .ok_or_else(|| ApiError::ProviderNotConfigured("Anthropic".into())),
        }
    }

    // --- Health ---

    pub fn health(&self) -> HealthResponse {
        HealthResponse {
            status: "ok".into(),
            service: "mock-llm-service".into(),
            version: "0.1.0".into(),
            sessions_count: self.sessions.len(),
            openai_configured: self.config.openai_api_key.is_some(),
            anthropic_configured: self.config.anthropic_api_key.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn test_state(dir: &TempDir) -> Arc<AppState> {
        let config = Config {
            data_dir: dir.path().to_path_buf(),
            openai_api_key: Some("sk-test-openai".into()),
            anthropic_api_key: Some("sk-test-anthropic".into()),
            ..Config::default()
        };
        AppState::new(config)
    }

    #[tokio::test]
    async fn test_create_session() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        let info = state
            .create_session("test".into(), SessionMode::Record, Provider::Openai, None)
            .await
            .unwrap();

        assert_eq!(info.name, "test");
        assert!(info.api_key.starts_with("mlm_"));
        assert_eq!(info.mode, SessionMode::Record);
        assert_eq!(info.recordings_count, 0);
    }

    #[tokio::test]
    async fn test_resolve_by_api_key() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        let info = state
            .create_session("test".into(), SessionMode::Record, Provider::Openai, None)
            .await
            .unwrap();

        let session = state.resolve_session_by_api_key(&info.api_key).unwrap();
        assert_eq!(session.id, info.id);
    }

    #[tokio::test]
    async fn test_resolve_unknown_key() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        let result = state.resolve_session_by_api_key("mlm_nonexistent");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_set_mode() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        let info = state
            .create_session("test".into(), SessionMode::Record, Provider::Openai, None)
            .await
            .unwrap();

        let updated = state
            .set_session_mode(&info.id, SessionMode::Replay)
            .await
            .unwrap();
        assert_eq!(updated.mode, SessionMode::Replay);
    }

    #[tokio::test]
    async fn test_delete_session() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        let info = state
            .create_session("test".into(), SessionMode::Record, Provider::Openai, None)
            .await
            .unwrap();

        state.delete_session(&info.id).await.unwrap();

        let result = state.get_session(&info.id).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_get_real_api_key() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        assert_eq!(
            state.get_real_api_key(&Provider::Openai).unwrap(),
            "sk-test-openai"
        );
        assert_eq!(
            state.get_real_api_key(&Provider::Anthropic).unwrap(),
            "sk-test-anthropic"
        );
    }

    #[tokio::test]
    async fn test_get_real_api_key_missing() {
        let dir = TempDir::new().unwrap();
        let config = Config {
            data_dir: dir.path().to_path_buf(),
            ..Config::default()
        };
        let state = AppState::new(config);

        assert!(state.get_real_api_key(&Provider::Openai).is_err());
        assert!(state.get_real_api_key(&Provider::Anthropic).is_err());
    }

    #[tokio::test]
    async fn test_health() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        let health = state.health();
        assert_eq!(health.status, "ok");
        assert_eq!(health.sessions_count, 0);
        assert!(health.openai_configured);
        assert!(health.anthropic_configured);
    }

    #[tokio::test]
    async fn test_load_from_disk() {
        let dir = TempDir::new().unwrap();
        let state = test_state(&dir);

        // Create sessions
        state
            .create_session("s1".into(), SessionMode::Record, Provider::Openai, None)
            .await
            .unwrap();
        state
            .create_session("s2".into(), SessionMode::Replay, Provider::Anthropic, None)
            .await
            .unwrap();

        // Create new state (simulates restart)
        let state2 = test_state(&dir);
        let count = state2.load_from_disk().await.unwrap();
        assert_eq!(count, 2);
        assert_eq!(state2.sessions.len(), 2);
    }
}
