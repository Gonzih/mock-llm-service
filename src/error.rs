use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
#[allow(dead_code)]
pub enum ApiError {
    #[error("Bad request: {0}")]
    BadRequest(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Unauthorized: invalid or missing API key")]
    Unauthorized,

    #[error("Session in wrong mode: {0}")]
    WrongMode(String),

    #[error("No matching recording for request hash: {0}")]
    NoRecording(String),

    #[error("Provider not configured: {0}")]
    ProviderNotConfigured(String),

    #[error("Upstream error: {0}")]
    Upstream(String),

    #[error("Internal error: {0}")]
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            Self::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg.clone()),
            Self::NotFound(msg) => (StatusCode::NOT_FOUND, msg.clone()),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, self.to_string()),
            Self::WrongMode(msg) => (StatusCode::CONFLICT, msg.clone()),
            Self::NoRecording(hash) => (
                StatusCode::NOT_FOUND,
                format!("No recording matches request hash: {}", hash),
            ),
            Self::ProviderNotConfigured(provider) => (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("{} API key not configured on server", provider),
            ),
            Self::Upstream(msg) => (StatusCode::BAD_GATEWAY, msg.clone()),
            Self::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg.clone()),
        };

        let body = ApiResponse::<()>::error(&message);
        (status, Json(body)).into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Serialize)]
pub struct ApiResponse<T: Serialize> {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl<T: Serialize> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn error(msg: &str) -> Self {
        Self {
            success: false,
            data: None,
            error: Some(msg.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_api_response_success() {
        let resp = ApiResponse::success("hello");
        assert!(resp.success);
        assert_eq!(resp.data, Some("hello"));
        assert!(resp.error.is_none());
    }

    #[test]
    fn test_api_response_error() {
        let resp = ApiResponse::<()>::error("bad thing");
        assert!(!resp.success);
        assert!(resp.data.is_none());
        assert_eq!(resp.error, Some("bad thing".into()));
    }

    #[test]
    fn test_error_display() {
        assert_eq!(
            ApiError::BadRequest("invalid json".into()).to_string(),
            "Bad request: invalid json"
        );
        assert_eq!(
            ApiError::NotFound("session xyz".into()).to_string(),
            "Not found: session xyz"
        );
        assert_eq!(
            ApiError::Unauthorized.to_string(),
            "Unauthorized: invalid or missing API key"
        );
    }
}
