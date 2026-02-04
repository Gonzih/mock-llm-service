use tokio::fs;
use tracing::{info, warn};

use crate::config::Config;
use crate::error::{ApiError, ApiResult};
use crate::types::{Recording, Session};

pub struct Storage {
    config: Config,
}

impl Storage {
    pub fn new(config: Config) -> Self {
        Self { config }
    }

    // --- Session operations ---

    pub async fn create_session(&self, session: &Session) -> ApiResult<()> {
        let recordings_dir = self.config.recordings_dir(&session.id);

        fs::create_dir_all(&recordings_dir)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to create session dir: {}", e)))?;

        let session_file = self.config.session_file(&session.id);
        let json = serde_json::to_string_pretty(session)
            .map_err(|e| ApiError::Internal(format!("Failed to serialize session: {}", e)))?;

        fs::write(&session_file, json)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to write session file: {}", e)))?;

        info!(session_id = %session.id, name = %session.name, "Session created on disk");
        Ok(())
    }

    pub async fn load_session(&self, session_id: &str) -> ApiResult<Session> {
        let session_file = self.config.session_file(session_id);
        let data = fs::read_to_string(&session_file)
            .await
            .map_err(|_| ApiError::NotFound(format!("Session {} not found", session_id)))?;

        serde_json::from_str(&data)
            .map_err(|e| ApiError::Internal(format!("Failed to parse session: {}", e)))
    }

    pub async fn save_session(&self, session: &Session) -> ApiResult<()> {
        let session_file = self.config.session_file(&session.id);
        let json = serde_json::to_string_pretty(session)
            .map_err(|e| ApiError::Internal(format!("Failed to serialize session: {}", e)))?;

        fs::write(&session_file, json)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to write session file: {}", e)))?;

        Ok(())
    }

    pub async fn delete_session(&self, session_id: &str) -> ApiResult<()> {
        let session_dir = self.config.session_dir(session_id);
        if !session_dir.exists() {
            return Err(ApiError::NotFound(format!(
                "Session {} not found",
                session_id
            )));
        }

        fs::remove_dir_all(&session_dir)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to delete session dir: {}", e)))?;

        info!(session_id = %session_id, "Session deleted from disk");
        Ok(())
    }

    pub async fn load_all_sessions(&self) -> ApiResult<Vec<Session>> {
        let sessions_dir = self.config.sessions_dir();
        if !sessions_dir.exists() {
            return Ok(vec![]);
        }

        let mut entries = fs::read_dir(&sessions_dir)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to read sessions dir: {}", e)))?;

        let mut sessions = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to read dir entry: {}", e)))?
        {
            if entry
                .file_type()
                .await
                .map(|t| t.is_dir())
                .unwrap_or(false)
            {
                let session_id = entry.file_name().to_string_lossy().to_string();
                match self.load_session(&session_id).await {
                    Ok(session) => sessions.push(session),
                    Err(e) => {
                        warn!(session_id = %session_id, error = %e, "Skipping corrupt session");
                    }
                }
            }
        }

        Ok(sessions)
    }

    // --- Recording operations ---

    pub async fn save_recording(&self, session_id: &str, recording: &Recording) -> ApiResult<()> {
        let file = self.config.recording_file(session_id, &recording.hash);
        let json = serde_json::to_string_pretty(recording)
            .map_err(|e| ApiError::Internal(format!("Failed to serialize recording: {}", e)))?;

        fs::write(&file, json)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to write recording: {}", e)))?;

        info!(session_id = %session_id, hash = %recording.hash, "Recording saved");
        Ok(())
    }

    pub async fn load_recording(&self, session_id: &str, hash: &str) -> ApiResult<Recording> {
        let file = self.config.recording_file(session_id, hash);
        let data = fs::read_to_string(&file)
            .await
            .map_err(|_| ApiError::NoRecording(hash.to_string()))?;

        serde_json::from_str(&data)
            .map_err(|e| ApiError::Internal(format!("Failed to parse recording: {}", e)))
    }

    pub async fn list_recordings(&self, session_id: &str) -> ApiResult<Vec<Recording>> {
        let recordings_dir = self.config.recordings_dir(session_id);
        if !recordings_dir.exists() {
            return Ok(vec![]);
        }

        let mut entries = fs::read_dir(&recordings_dir)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to read recordings dir: {}", e)))?;

        let mut recordings = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to read dir entry: {}", e)))?
        {
            let path = entry.path();
            if path.extension().map(|e| e == "json").unwrap_or(false) {
                match fs::read_to_string(&path).await {
                    Ok(data) => match serde_json::from_str::<Recording>(&data) {
                        Ok(rec) => recordings.push(rec),
                        Err(e) => {
                            warn!(path = %path.display(), error = %e, "Skipping corrupt recording");
                        }
                    },
                    Err(e) => {
                        warn!(path = %path.display(), error = %e, "Failed to read recording file");
                    }
                }
            }
        }

        recordings.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        Ok(recordings)
    }

    pub async fn count_recordings(&self, session_id: &str) -> usize {
        let recordings_dir = self.config.recordings_dir(session_id);
        if !recordings_dir.exists() {
            return 0;
        }

        match fs::read_dir(&recordings_dir).await {
            Ok(mut entries) => {
                let mut count = 0;
                while let Ok(Some(entry)) = entries.next_entry().await {
                    if entry
                        .path()
                        .extension()
                        .map(|e| e == "json")
                        .unwrap_or(false)
                    {
                        count += 1;
                    }
                }
                count
            }
            Err(_) => 0,
        }
    }

    pub async fn update_recording(
        &self,
        session_id: &str,
        hash: &str,
        response_body: serde_json::Value,
        response_headers: Option<serde_json::Map<String, serde_json::Value>>,
    ) -> ApiResult<Recording> {
        let mut recording = self.load_recording(session_id, hash).await?;
        recording.response.body = response_body;
        if let Some(headers) = response_headers {
            recording.response.headers = headers;
        }
        self.save_recording(session_id, &recording).await?;
        Ok(recording)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::*;
    use tempfile::TempDir;

    fn test_config(dir: &TempDir) -> Config {
        Config {
            data_dir: dir.path().to_path_buf(),
            ..Config::default()
        }
    }

    #[tokio::test]
    async fn test_create_and_load_session() {
        let dir = TempDir::new().unwrap();
        let storage = Storage::new(test_config(&dir));

        let session = Session::new("test".into(), SessionMode::Record, Provider::Openai, None);
        storage.create_session(&session).await.unwrap();

        let loaded = storage.load_session(&session.id).await.unwrap();
        assert_eq!(loaded.id, session.id);
        assert_eq!(loaded.name, "test");
        assert_eq!(loaded.mode, SessionMode::Record);
    }

    #[tokio::test]
    async fn test_list_sessions() {
        let dir = TempDir::new().unwrap();
        let storage = Storage::new(test_config(&dir));

        let s1 = Session::new("first".into(), SessionMode::Record, Provider::Openai, None);
        let s2 = Session::new("second".into(), SessionMode::Replay, Provider::Anthropic, None);
        storage.create_session(&s1).await.unwrap();
        storage.create_session(&s2).await.unwrap();

        let sessions = storage.load_all_sessions().await.unwrap();
        assert_eq!(sessions.len(), 2);
    }

    #[tokio::test]
    async fn test_delete_session() {
        let dir = TempDir::new().unwrap();
        let storage = Storage::new(test_config(&dir));

        let session = Session::new("delete-me".into(), SessionMode::Record, Provider::Openai, None);
        storage.create_session(&session).await.unwrap();
        storage.delete_session(&session.id).await.unwrap();

        let result = storage.load_session(&session.id).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_save_and_load_recording() {
        let dir = TempDir::new().unwrap();
        let storage = Storage::new(test_config(&dir));

        let session = Session::new("test".into(), SessionMode::Record, Provider::Openai, None);
        storage.create_session(&session).await.unwrap();

        let recording = Recording {
            hash: "abc123def456".into(),
            provider: Provider::Openai,
            timestamp: chrono::Utc::now(),
            request: RecordedRequest {
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                headers: serde_json::Map::new(),
                body: serde_json::json!({"model": "gpt-4"}),
            },
            response: RecordedResponse {
                status: 200,
                headers: serde_json::Map::new(),
                body: serde_json::json!({"choices": []}),
            },
            streamed: false,
            stream_events: vec![],
        };
        storage.save_recording(&session.id, &recording).await.unwrap();

        let loaded = storage.load_recording(&session.id, "abc123def456").await.unwrap();
        assert_eq!(loaded.hash, "abc123def456");
        assert_eq!(loaded.response.status, 200);
    }

    #[tokio::test]
    async fn test_list_recordings() {
        let dir = TempDir::new().unwrap();
        let storage = Storage::new(test_config(&dir));

        let session = Session::new("test".into(), SessionMode::Record, Provider::Openai, None);
        storage.create_session(&session).await.unwrap();

        for i in 0..3 {
            let recording = Recording {
                hash: format!("hash_{}", i),
                provider: Provider::Openai,
                timestamp: chrono::Utc::now(),
                request: RecordedRequest {
                    method: "POST".into(),
                    path: "/v1/chat/completions".into(),
                    headers: serde_json::Map::new(),
                    body: serde_json::json!({}),
                },
                response: RecordedResponse {
                    status: 200,
                    headers: serde_json::Map::new(),
                    body: serde_json::json!({}),
                },
                streamed: false,
                stream_events: vec![],
            };
            storage.save_recording(&session.id, &recording).await.unwrap();
        }

        let recordings = storage.list_recordings(&session.id).await.unwrap();
        assert_eq!(recordings.len(), 3);
    }

    #[tokio::test]
    async fn test_update_recording() {
        let dir = TempDir::new().unwrap();
        let storage = Storage::new(test_config(&dir));

        let session = Session::new("test".into(), SessionMode::Record, Provider::Openai, None);
        storage.create_session(&session).await.unwrap();

        let recording = Recording {
            hash: "tweak_me".into(),
            provider: Provider::Openai,
            timestamp: chrono::Utc::now(),
            request: RecordedRequest {
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                headers: serde_json::Map::new(),
                body: serde_json::json!({}),
            },
            response: RecordedResponse {
                status: 200,
                headers: serde_json::Map::new(),
                body: serde_json::json!({"original": true}),
            },
            streamed: false,
            stream_events: vec![],
        };
        storage.save_recording(&session.id, &recording).await.unwrap();

        let updated = storage
            .update_recording(
                &session.id,
                "tweak_me",
                serde_json::json!({"tweaked": true}),
                None,
            )
            .await
            .unwrap();
        assert_eq!(updated.response.body, serde_json::json!({"tweaked": true}));

        // Verify persisted
        let loaded = storage.load_recording(&session.id, "tweak_me").await.unwrap();
        assert_eq!(loaded.response.body, serde_json::json!({"tweaked": true}));
    }

    #[tokio::test]
    async fn test_count_recordings() {
        let dir = TempDir::new().unwrap();
        let storage = Storage::new(test_config(&dir));

        let session = Session::new("test".into(), SessionMode::Record, Provider::Openai, None);
        storage.create_session(&session).await.unwrap();
        assert_eq!(storage.count_recordings(&session.id).await, 0);

        let recording = Recording {
            hash: "one".into(),
            provider: Provider::Openai,
            timestamp: chrono::Utc::now(),
            request: RecordedRequest {
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                headers: serde_json::Map::new(),
                body: serde_json::json!({}),
            },
            response: RecordedResponse {
                status: 200,
                headers: serde_json::Map::new(),
                body: serde_json::json!({}),
            },
            streamed: false,
            stream_events: vec![],
        };
        storage.save_recording(&session.id, &recording).await.unwrap();
        assert_eq!(storage.count_recordings(&session.id).await, 1);
    }
}
