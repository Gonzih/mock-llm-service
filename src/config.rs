use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub openai_api_key: Option<String>,
    pub anthropic_api_key: Option<String>,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            host: std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".into()),
            port: std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(8081),
            data_dir: std::env::var("DATA_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("./data")),
            openai_api_key: std::env::var("OPENAI_API_KEY").ok(),
            anthropic_api_key: std::env::var("ANTHROPIC_API_KEY").ok(),
        }
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.data_dir.join("sessions")
    }

    pub fn session_dir(&self, session_id: &str) -> PathBuf {
        self.sessions_dir().join(session_id)
    }

    pub fn session_file(&self, session_id: &str) -> PathBuf {
        self.session_dir(session_id).join("session.json")
    }

    pub fn recordings_dir(&self, session_id: &str) -> PathBuf {
        self.session_dir(session_id).join("recordings")
    }

    pub fn recording_file(&self, session_id: &str, hash: &str) -> PathBuf {
        self.recordings_dir(session_id).join(format!("{}.json", hash))
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".into(),
            port: 8081,
            data_dir: PathBuf::from("./data"),
            openai_api_key: None,
            anthropic_api_key: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert_eq!(config.host, "0.0.0.0");
        assert_eq!(config.port, 8081);
        assert_eq!(config.data_dir, PathBuf::from("./data"));
        assert!(config.openai_api_key.is_none());
        assert!(config.anthropic_api_key.is_none());
    }

    #[test]
    fn test_paths() {
        let config = Config {
            data_dir: PathBuf::from("/tmp/test"),
            ..Config::default()
        };
        assert_eq!(config.sessions_dir(), PathBuf::from("/tmp/test/sessions"));
        assert_eq!(
            config.session_dir("abc"),
            PathBuf::from("/tmp/test/sessions/abc")
        );
        assert_eq!(
            config.session_file("abc"),
            PathBuf::from("/tmp/test/sessions/abc/session.json")
        );
        assert_eq!(
            config.recordings_dir("abc"),
            PathBuf::from("/tmp/test/sessions/abc/recordings")
        );
        assert_eq!(
            config.recording_file("abc", "hash123"),
            PathBuf::from("/tmp/test/sessions/abc/recordings/hash123.json")
        );
    }
}
