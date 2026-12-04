# ADR-0001: Tauri 2 Desktop Host, Sidecar Lifecycle & UI Submodule

**Status:** Accepted  
**Date:** 2026-12-03  

## Context
Packaging Gloamy as a native desktop app requires Tauri 2 Rust host code, platform-specific WebKit/WebKitGTK bundlers, and a daemon sidecar manager (`src-tauri/src/manager.rs`) communicating over a local Unix control socket. Mixing this into `gloamy-frontend-web` would force Rust and Linux WebKitGTK system libraries onto browser-only contributors and CI.

## Decision
1. **Dedicated Tauri 2 Host Repo:** Keep `gloamy-frontend-desktop` separate from `gloamy-frontend-web` and `gloamy-backend`.
2. **Clean `ui/` Submodule:** Pin `gloamy-frontend-web` as `ui/` and stage `git -C ui archive HEAD` via `scripts/prepare-ui.sh` (no overlay patches).
3. **English-Only Documentation:** Consolidate `docs/i18n/en/desktop-app.md` into `docs/desktop-app.md` and drop the legacy 6-locale `docs/i18n/` tree.

## Consequences
- Desktop releases pin exact backend (`backend-version.txt`) and web UI (`ui` submodule) revisions deterministically.
- Linux desktop builds require `libwebkit2gtk-4.1-dev` + `libsoup-3.0-dev` + `libjavascriptcoregtk-4.1-dev`.
