# Mock LLM Service - Technical Specification

## Purpose

Record/replay LLM proxy for **reproducible agent testing**. Sits between agent code and real LLM APIs, capturing request/response pairs as "cassettes" that can be replayed deterministically without hitting real APIs.

## Core Concepts

### API Key as Session ID
- Each test session gets a unique API key (UUID-based)
- Agents configure this key as their LLM API key
- The service maps the key to a session containing recordings
- Real LLM API keys are stored server-side, never exposed to agents

### Two Modes

| Mode | Behavior |
|------|----------|
| **RECORD** | Proxy requests to real LLM, capture request + response as recording |
| **REPLAY** | Match incoming request to stored recording via hash, return cached response |

### Request Hashing Strategy
Requests are hashed for matching in REPLAY mode. The hash is computed from:
- **Model name** (e.g., `gpt-4`, `claude-sonnet-4-5-20250929`)
- **Messages array** (role + content, normalized)
- **Tools/functions** (if present, sorted by name)
- **Temperature** (rounded to 2 decimal places)
- **System prompt** (if present)

Excluded from hash (vary between runs):
- `stream` flag (same content, different delivery)
- `max_tokens` (doesn't affect matching)
- API key headers
- Request IDs, timestamps

Hash algorithm: SHA-256 → hex string (first 16 chars used as recording ID)

### Response Tweaking
Stored recordings can be edited to inject:
- Modified responses for testing error handling
- Specific tool call responses for testing agent behavior
- Malformed responses for robustness testing
- Rate limit / error responses for resilience testing

---

## API Surface

### LLM Proxy Endpoints (what agents talk to)

#### `POST /v1/chat/completions` — OpenAI-compatible
- Headers: `Authorization: Bearer {session-api-key}`
- Body: Standard OpenAI chat completion request
- RECORD: proxies to `https://api.openai.com/v1/chat/completions`
- REPLAY: returns matched recording
- Supports `stream: true` (SSE) and `stream: false` (JSON)

#### `POST /v1/messages` — Anthropic-compatible
- Headers: `x-api-key: {session-api-key}`, `anthropic-version: 2023-06-01`
- Body: Standard Anthropic messages request
- RECORD: proxies to `https://api.anthropic.com/v1/messages`
- REPLAY: returns matched recording
- Supports `stream: true` (SSE) and `stream: false` (JSON)

### Session Management Endpoints

#### `POST /sessions` — Create session
```json
// Request
{
  "name": "my-test-session",
  "mode": "record",           // "record" or "replay"
  "provider": "openai",       // "openai" or "anthropic"
  "description": "Testing agent tool use flow"
}

// Response
{
  "success": true,
  "data": {
    "id": "uuid",
    "name": "my-test-session",
    "api_key": "mlm_xxxxxxxx",   // Use this as LLM API key
    "mode": "record",
    "provider": "openai",
    "recordings_count": 0,
    "created_at": "2026-02-04T..."
  }
}
```

#### `GET /sessions` — List all sessions
#### `GET /sessions/:id` — Get session details
#### `POST /sessions/:id/mode` — Switch mode
```json
{ "mode": "replay" }
```

#### `DELETE /sessions/:id` — Delete session + all recordings

### Recording Management Endpoints

#### `GET /sessions/:id/recordings` — List recordings
#### `GET /sessions/:id/recordings/:hash` — View specific recording
#### `PUT /sessions/:id/recordings/:hash` — Edit response (tweaking)
```json
{
  "response_body": { ... },    // Modified response
  "response_headers": { ... }  // Optional header overrides
}
```

### Health & Info

#### `GET /health` — Health check
#### `GET /` — Service info page

---

## Storage Format

```
{DATA_DIR}/
  sessions/
    {session-id}/
      session.json              # Session metadata
      recordings/
        {hash}.json             # Individual recording cassette
```

### session.json
```json
{
  "id": "uuid",
  "name": "my-test-session",
  "api_key": "mlm_xxxxxxxx",
  "mode": "record",
  "provider": "openai",
  "description": "...",
  "created_at": "2026-02-04T...",
  "updated_at": "2026-02-04T..."
}
```

### Recording cassette ({hash}.json)
```json
{
  "hash": "a1b2c3d4e5f6g7h8",
  "provider": "openai",
  "timestamp": "2026-02-04T...",
  "request": {
    "method": "POST",
    "path": "/v1/chat/completions",
    "headers": { "content-type": "application/json" },
    "body": { ... }
  },
  "response": {
    "status": 200,
    "headers": { "content-type": "application/json" },
    "body": { ... }
  },
  "streamed": false,
  "stream_events": []           // SSE events if streamed
}
```

---

## SSE Streaming Support

When `stream: true`:
- **RECORD mode**: Proxy SSE stream to client in real-time, buffer all events, save complete event list to recording
- **REPLAY mode**: Replay stored SSE events with small delays between chunks to simulate real streaming
- Stream events stored as array of `{event, data}` objects in `stream_events` field

---

## Configuration (Environment Variables)

| Variable | Default | Description |
|----------|---------|-------------|
| `HOST` | `0.0.0.0` | Bind address |
| `PORT` | `8081` | Port (different from id-service 8080) |
| `DATA_DIR` | `./data` | Storage directory |
| `OPENAI_API_KEY` | — | Real OpenAI API key for RECORD mode |
| `ANTHROPIC_API_KEY` | — | Real Anthropic API key for RECORD mode |
| `RUST_LOG` | `mock_llm_service=info` | Log level |

---

## Security Notes

- Session API keys (`mlm_*`) only work against this service
- Real LLM API keys never leave the server
- No authentication on session management endpoints (local dev tool)
- Not intended for production deployment

---

## Use Cases

1. **Deterministic Agent Testing**: Record a session once, replay forever
2. **CI/CD Pipelines**: No real API calls needed, fast and free
3. **Response Injection**: Edit recordings to test edge cases
4. **Multi-Provider Testing**: Same session can proxy to OpenAI or Anthropic
5. **Pentesting Agents**: Inject malicious/malformed responses to test agent resilience
