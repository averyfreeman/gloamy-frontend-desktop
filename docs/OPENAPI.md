# Gloamy Desktop — OpenAPI & Tauri IPC Reference (`docs/openapi.json`)

- **Spec File:** [`docs/openapi.json`](./openapi.json)
- **HTTP/WS Parity (via embedded Web UI):** **17 / 22** backend operations wired (5 missing)
- **Native Tauri IPC Commands:** **4** implemented

## Desktop-Perspective Relationship Diagram

Solid arrows (`-->`) show active Desktop/Web-UI paths; dashed arrows (`-.->`) show backend endpoints not yet wired in the embedded UI.

```mermaid
flowchart LR
    DT_SHELL["Tauri 2 Shell\n(src-tauri/src/manager.rs)"]
    DT_UI["Embedded Web UI\n(.desktop-build/ui)"]
    DT_TODO["Unwired Desktop/UI Features"]

    IPC["Tauri IPC Commands\nget_daemon_status, request_pairing_code,\nget/set_keep_daemon_running"]
    EP_HTTP["Implemented HTTP/SSE Routes\n/pair, /health, /api/chat, /api/history,\n/api/status, /api/cost*, /api/config, /api/memory*, /api/cron*"]
    EP_MISS["Unwired Backend Routes\n/api/auth/*, /ws/chat, /api/openapi.json"]

    D["gloamy-backend Sidecar\n(gloamy / gloamyd)"]

    DT_SHELL --> IPC
    IPC --> D
    DT_UI --> EP_HTTP
    DT_TODO -.->|"missing"| EP_MISS
    EP_HTTP --> D
    EP_MISS --> D
```

## Tauri IPC Surface

| Command | Source File | Status |
| :--- | :--- | :--- |
| `get_daemon_status` | `src-tauri/src/main.rs` | implemented |
| `get_keep_daemon_running` | `src-tauri/src/main.rs` | implemented |
| `request_pairing_code` | `src-tauri/src/main.rs` | implemented |
| `set_keep_daemon_running` | `src-tauri/src/main.rs` | implemented |

## Backend API Parity Table

| Endpoint | Status | Transport |
| :--- | :--- | :--- |
| `POST /api/auth/login` | **missing** | _not wired_ |
| `POST /api/auth/logout` | **missing** | _not wired_ |
| `GET /api/auth/session` | **missing** | _not wired_ |
| `POST /api/chat` | **implemented** | embedded web UI |
| `GET /api/config` | **implemented** | embedded web UI |
| `PUT /api/config` | **implemented** | embedded web UI |
| `GET /api/cost` | **implemented** | embedded web UI |
| `GET /api/cost/timeline` | **implemented** | embedded web UI |
| `GET /api/cron` | **implemented** | embedded web UI |
| `POST /api/cron` | **implemented** | embedded web UI |
| `DELETE /api/cron/{id}` | **implemented** | embedded web UI |
| `GET /api/events` | **implemented** | embedded web UI |
| `GET /api/history` | **implemented** | embedded web UI |
| `GET /api/memory` | **implemented** | embedded web UI |
| `POST /api/memory` | **implemented** | embedded web UI |
| `DELETE /api/memory/{key}` | **implemented** | embedded web UI |
| `GET /api/openapi.json` | **missing** | _not wired_ |
| `GET /api/session/{thread_id}` | **implemented** | embedded web UI |
| `GET /api/status` | **implemented** | embedded web UI |
| `GET /health` | **implemented** | embedded web UI |
| `POST /pair` | **implemented** | embedded web UI |
| `GET /ws/chat` | **missing** | _not wired_ |
