use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use chrono::Utc;
use futures::StreamExt;
use tracing::{info, warn};

use crate::error::ApiError;
use crate::hash::compute_request_hash;
use crate::state::AppState;
use crate::types::*;

/// Extract the mock API key from request headers.
/// OpenAI: `Authorization: Bearer mlm_xxx`
/// Anthropic: `x-api-key: mlm_xxx`
pub fn extract_api_key(headers: &HeaderMap) -> Option<String> {
    // Try Bearer token first (OpenAI style)
    if let Some(auth) = headers.get("authorization") {
        if let Ok(val) = auth.to_str() {
            if let Some(token) = val.strip_prefix("Bearer ") {
                return Some(token.to_string());
            }
        }
    }

    // Try x-api-key (Anthropic style)
    if let Some(key) = headers.get("x-api-key") {
        if let Ok(val) = key.to_str() {
            return Some(val.to_string());
        }
    }

    None
}

/// Determine if the request is asking for streaming
fn is_streaming(body: &serde_json::Value) -> bool {
    body.get("stream")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Handle an LLM proxy request (both OpenAI and Anthropic paths converge here)
pub async fn handle_proxy_request(
    state: Arc<AppState>,
    headers: HeaderMap,
    path: &str,
    body: serde_json::Value,
    provider: Provider,
) -> Result<Response, ApiError> {
    let api_key = extract_api_key(&headers).ok_or(ApiError::Unauthorized)?;
    let session = state.resolve_session_by_api_key(&api_key)?;

    if session.provider != provider {
        return Err(ApiError::BadRequest(format!(
            "Session is configured for {} but request is for {}",
            session.provider, provider
        )));
    }

    let request_hash = compute_request_hash(&body);
    let streaming = is_streaming(&body);

    info!(
        session_id = %session.id,
        mode = ?session.mode,
        hash = %request_hash,
        streaming,
        "Proxy request"
    );

    match session.mode {
        SessionMode::Record => {
            handle_record(state, &session, path, &body, &request_hash, streaming, provider).await
        }
        SessionMode::Replay => {
            handle_replay(state, &session, &request_hash, streaming).await
        }
    }
}

/// RECORD mode: proxy to real LLM, capture response
async fn handle_record(
    state: Arc<AppState>,
    session: &Session,
    path: &str,
    body: &serde_json::Value,
    request_hash: &str,
    streaming: bool,
    provider: Provider,
) -> Result<Response, ApiError> {
    let real_api_key = state.get_real_api_key(&provider)?;
    let upstream_url = format!("{}{}", provider.upstream_url(), path);

    // Build upstream request
    let mut req_builder = state.http_client.post(&upstream_url);

    match provider {
        Provider::Openai => {
            req_builder = req_builder.header("Authorization", format!("Bearer {}", real_api_key));
        }
        Provider::Anthropic => {
            req_builder = req_builder
                .header("x-api-key", &real_api_key)
                .header("anthropic-version", "2023-06-01");
        }
    }

    req_builder = req_builder
        .header("Content-Type", "application/json")
        .json(body);

    let upstream_resp = req_builder
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to reach upstream: {}", e)))?;

    let resp_status = upstream_resp.status().as_u16();
    let resp_headers: serde_json::Map<String, serde_json::Value> = upstream_resp
        .headers()
        .iter()
        .filter(|(name, _)| {
            let n = name.as_str();
            n == "content-type" || n.starts_with("x-") || n == "openai-organization"
        })
        .map(|(name, value)| {
            (
                name.to_string(),
                serde_json::Value::String(value.to_str().unwrap_or("").to_string()),
            )
        })
        .collect();

    // Build request record
    let recorded_request = RecordedRequest {
        method: "POST".into(),
        path: path.to_string(),
        headers: serde_json::Map::new(), // Don't store auth headers
        body: body.clone(),
    };

    if streaming {
        // Collect SSE stream, forward to client, and save
        let content_type = upstream_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("text/event-stream")
            .to_string();

        let mut stream = upstream_resp.bytes_stream();
        let mut all_bytes = Vec::new();

        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => all_bytes.extend_from_slice(&bytes),
                Err(e) => {
                    warn!("Stream error: {}", e);
                    break;
                }
            }
        }

        // Parse SSE events from collected bytes
        let raw_text = String::from_utf8_lossy(&all_bytes);
        let stream_events = parse_sse_events(&raw_text);

        // Build a combined response body from the last data event
        let final_body = stream_events
            .last()
            .and_then(|e| {
                if e.data == "[DONE]" {
                    // For OpenAI, the second-to-last has the actual data
                    stream_events.iter().rev().find(|ev| ev.data != "[DONE]")
                } else {
                    Some(e)
                }
            })
            .and_then(|e| serde_json::from_str::<serde_json::Value>(&e.data).ok())
            .unwrap_or(serde_json::Value::Null);

        let recording = Recording {
            hash: request_hash.to_string(),
            provider,
            timestamp: Utc::now(),
            request: recorded_request,
            response: RecordedResponse {
                status: resp_status,
                headers: resp_headers,
                body: final_body,
            },
            streamed: true,
            stream_events,
        };

        state
            .storage
            .save_recording(&session.id, &recording)
            .await?;

        // Return collected stream to client
        Ok(Response::builder()
            .status(StatusCode::from_u16(resp_status).unwrap_or(StatusCode::OK))
            .header("content-type", content_type)
            .body(Body::from(Bytes::from(all_bytes)))
            .unwrap())
    } else {
        // Non-streaming: read full response body
        let resp_body_bytes = upstream_resp
            .bytes()
            .await
            .map_err(|e| ApiError::Upstream(format!("Failed to read response: {}", e)))?;

        let resp_body: serde_json::Value = serde_json::from_slice(&resp_body_bytes)
            .unwrap_or(serde_json::Value::String(
                String::from_utf8_lossy(&resp_body_bytes).to_string(),
            ));

        let recording = Recording {
            hash: request_hash.to_string(),
            provider,
            timestamp: Utc::now(),
            request: recorded_request,
            response: RecordedResponse {
                status: resp_status,
                headers: resp_headers.clone(),
                body: resp_body.clone(),
            },
            streamed: false,
            stream_events: vec![],
        };

        state
            .storage
            .save_recording(&session.id, &recording)
            .await?;

        let mut response = Response::builder()
            .status(StatusCode::from_u16(resp_status).unwrap_or(StatusCode::OK));

        for (key, val) in &resp_headers {
            if let Some(s) = val.as_str() {
                if let Ok(hv) = HeaderValue::from_str(s) {
                    response = response.header(key.as_str(), hv);
                }
            }
        }

        Ok(response
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&resp_body).unwrap()))
            .unwrap())
    }
}

/// REPLAY mode: find matching recording and return it
async fn handle_replay(
    state: Arc<AppState>,
    session: &Session,
    request_hash: &str,
    streaming: bool,
) -> Result<Response, ApiError> {
    let recording = state
        .storage
        .load_recording(&session.id, request_hash)
        .await?;

    info!(
        session_id = %session.id,
        hash = %request_hash,
        "Replaying recording"
    );

    if streaming && recording.streamed && !recording.stream_events.is_empty() {
        // Replay SSE stream
        let events = recording.stream_events.clone();
        let stream = futures::stream::iter(events.into_iter().map(|event| {
            let mut chunk = String::new();
            if let Some(ref evt) = event.event {
                chunk.push_str(&format!("event: {}\n", evt));
            }
            chunk.push_str(&format!("data: {}\n\n", event.data));
            Ok::<_, std::convert::Infallible>(chunk)
        }));

        Ok(Response::builder()
            .status(StatusCode::from_u16(recording.response.status).unwrap_or(StatusCode::OK))
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .body(Body::from_stream(stream))
            .unwrap())
    } else {
        // Return non-streaming response
        let mut response = Response::builder()
            .status(StatusCode::from_u16(recording.response.status).unwrap_or(StatusCode::OK));

        for (key, val) in &recording.response.headers {
            if let Some(s) = val.as_str() {
                if let Ok(hv) = HeaderValue::from_str(s) {
                    response = response.header(key.as_str(), hv);
                }
            }
        }

        Ok(response
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_vec(&recording.response.body).unwrap(),
            ))
            .unwrap())
    }
}

/// Parse SSE events from raw text
fn parse_sse_events(text: &str) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    let mut current_event: Option<String> = None;
    let mut current_data = String::new();

    for line in text.lines() {
        if line.starts_with("event: ") {
            current_event = Some(line[7..].to_string());
        } else if line.starts_with("data: ") {
            if !current_data.is_empty() {
                // Flush previous data line as its own event
                events.push(StreamEvent {
                    event: current_event.take(),
                    data: std::mem::take(&mut current_data),
                });
            }
            current_data = line[6..].to_string();
        } else if line.is_empty() && !current_data.is_empty() {
            events.push(StreamEvent {
                event: current_event.take(),
                data: std::mem::take(&mut current_data),
            });
        }
    }

    // Flush remaining
    if !current_data.is_empty() {
        events.push(StreamEvent {
            event: current_event,
            data: current_data,
        });
    }

    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    #[test]
    fn test_extract_api_key_bearer() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer mlm_abc123".parse().unwrap());
        assert_eq!(extract_api_key(&headers), Some("mlm_abc123".into()));
    }

    #[test]
    fn test_extract_api_key_x_api_key() {
        let mut headers = HeaderMap::new();
        headers.insert("x-api-key", "mlm_abc123".parse().unwrap());
        assert_eq!(extract_api_key(&headers), Some("mlm_abc123".into()));
    }

    #[test]
    fn test_extract_api_key_missing() {
        let headers = HeaderMap::new();
        assert_eq!(extract_api_key(&headers), None);
    }

    #[test]
    fn test_extract_api_key_bearer_preferred() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer mlm_bearer".parse().unwrap());
        headers.insert("x-api-key", "mlm_xapi".parse().unwrap());
        assert_eq!(extract_api_key(&headers), Some("mlm_bearer".into()));
    }

    #[test]
    fn test_is_streaming() {
        assert!(is_streaming(&serde_json::json!({"stream": true})));
        assert!(!is_streaming(&serde_json::json!({"stream": false})));
        assert!(!is_streaming(&serde_json::json!({"model": "gpt-4"})));
    }

    #[test]
    fn test_parse_sse_events_openai() {
        let text = r#"data: {"id":"chatcmpl-1","choices":[{"delta":{"content":"Hello"}}]}

data: {"id":"chatcmpl-1","choices":[{"delta":{"content":" world"}}]}

data: [DONE]

"#;
        let events = parse_sse_events(text);
        assert_eq!(events.len(), 3);
        assert!(events[0].data.contains("Hello"));
        assert!(events[1].data.contains("world"));
        assert_eq!(events[2].data, "[DONE]");
    }

    #[test]
    fn test_parse_sse_events_anthropic() {
        let text = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1"}}

event: content_block_delta
data: {"type":"content_block_delta","delta":{"text":"Hi"}}

event: message_stop
data: {"type":"message_stop"}

"#;
        let events = parse_sse_events(text);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].event, Some("message_start".into()));
        assert_eq!(events[1].event, Some("content_block_delta".into()));
        assert_eq!(events[2].event, Some("message_stop".into()));
    }

    #[test]
    fn test_parse_sse_events_empty() {
        let events = parse_sse_events("");
        assert!(events.is_empty());
    }
}
