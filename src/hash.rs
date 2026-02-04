use sha2::{Digest, Sha256};
use serde_json::Value;

/// Compute a deterministic hash for an LLM request body.
/// Includes: model, messages, tools, temperature, system.
/// Excludes: stream, max_tokens, api keys, request IDs.
pub fn compute_request_hash(body: &Value) -> String {
    let mut hasher = Sha256::new();

    // Model
    if let Some(model) = body.get("model").and_then(|v| v.as_str()) {
        hasher.update(b"model:");
        hasher.update(model.as_bytes());
        hasher.update(b"\n");
    }

    // Messages (OpenAI format) or messages array
    if let Some(messages) = body.get("messages").and_then(|v| v.as_array()) {
        hasher.update(b"messages:");
        for msg in messages {
            hash_message(&mut hasher, msg);
        }
        hasher.update(b"\n");
    }

    // System prompt (Anthropic format - top-level string or array)
    if let Some(system) = body.get("system") {
        hasher.update(b"system:");
        match system {
            Value::String(s) => {
                hasher.update(s.as_bytes());
            }
            Value::Array(parts) => {
                let normalized = serde_json::to_string(parts).unwrap_or_default();
                hasher.update(normalized.as_bytes());
            }
            _ => {}
        }
        hasher.update(b"\n");
    }

    // Tools/functions (sorted by name for determinism)
    if let Some(tools) = body.get("tools").and_then(|v| v.as_array()) {
        hasher.update(b"tools:");
        let mut tool_strs: Vec<String> = tools
            .iter()
            .map(|t| {
                // Sort each tool's JSON keys for determinism
                serde_json::to_string(t).unwrap_or_default()
            })
            .collect();
        tool_strs.sort();
        for t in &tool_strs {
            hasher.update(t.as_bytes());
        }
        hasher.update(b"\n");
    }

    // Temperature (rounded to 2 decimal places)
    if let Some(temp) = body.get("temperature").and_then(|v| v.as_f64()) {
        hasher.update(b"temperature:");
        hasher.update(format!("{:.2}", temp).as_bytes());
        hasher.update(b"\n");
    }

    let result = hasher.finalize();
    hex::encode(&result[..8]) // 16 hex chars
}

fn hash_message(hasher: &mut Sha256, msg: &Value) {
    if let Some(role) = msg.get("role").and_then(|v| v.as_str()) {
        hasher.update(role.as_bytes());
        hasher.update(b":");
    }

    // String content (simple case)
    if let Some(content) = msg.get("content").and_then(|v| v.as_str()) {
        hasher.update(content.as_bytes());
    }
    // Array content (multi-part messages)
    else if let Some(content) = msg.get("content").and_then(|v| v.as_array()) {
        let normalized = serde_json::to_string(content).unwrap_or_default();
        hasher.update(normalized.as_bytes());
    }

    // Tool calls in the message
    if let Some(tool_calls) = msg.get("tool_calls").and_then(|v| v.as_array()) {
        let normalized = serde_json::to_string(tool_calls).unwrap_or_default();
        hasher.update(normalized.as_bytes());
    }

    // Tool call ID (for tool result messages)
    if let Some(tool_call_id) = msg.get("tool_call_id").and_then(|v| v.as_str()) {
        hasher.update(b"tool_call_id:");
        hasher.update(tool_call_id.as_bytes());
    }

    hasher.update(b"|");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_basic_hash() {
        let body = json!({
            "model": "gpt-4",
            "messages": [
                {"role": "user", "content": "hello"}
            ]
        });
        let hash = compute_request_hash(&body);
        assert_eq!(hash.len(), 16);

        // Same input -> same hash
        let hash2 = compute_request_hash(&body);
        assert_eq!(hash, hash2);
    }

    #[test]
    fn test_different_messages_different_hash() {
        let body1 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}]
        });
        let body2 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "goodbye"}]
        });
        assert_ne!(compute_request_hash(&body1), compute_request_hash(&body2));
    }

    #[test]
    fn test_stream_flag_ignored() {
        let body1 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": true
        });
        let body2 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": false
        });
        assert_eq!(compute_request_hash(&body1), compute_request_hash(&body2));
    }

    #[test]
    fn test_max_tokens_ignored() {
        let body1 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 100
        });
        let body2 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 4096
        });
        assert_eq!(compute_request_hash(&body1), compute_request_hash(&body2));
    }

    #[test]
    fn test_temperature_rounding() {
        let body1 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}],
            "temperature": 0.70000001
        });
        let body2 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}],
            "temperature": 0.7
        });
        assert_eq!(compute_request_hash(&body1), compute_request_hash(&body2));
    }

    #[test]
    fn test_different_model_different_hash() {
        let body1 = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "hello"}]
        });
        let body2 = json!({
            "model": "gpt-3.5-turbo",
            "messages": [{"role": "user", "content": "hello"}]
        });
        assert_ne!(compute_request_hash(&body1), compute_request_hash(&body2));
    }

    #[test]
    fn test_anthropic_system_prompt() {
        let body1 = json!({
            "model": "claude-sonnet-4-5-20250929",
            "system": "You are a helpful assistant",
            "messages": [{"role": "user", "content": "hello"}]
        });
        let body2 = json!({
            "model": "claude-sonnet-4-5-20250929",
            "system": "You are an evil assistant",
            "messages": [{"role": "user", "content": "hello"}]
        });
        assert_ne!(compute_request_hash(&body1), compute_request_hash(&body2));
    }

    #[test]
    fn test_with_tools() {
        let body = json!({
            "model": "gpt-4",
            "messages": [{"role": "user", "content": "what time is it"}],
            "tools": [
                {"type": "function", "function": {"name": "get_time", "parameters": {}}}
            ]
        });
        let hash = compute_request_hash(&body);
        assert_eq!(hash.len(), 16);
    }
}
