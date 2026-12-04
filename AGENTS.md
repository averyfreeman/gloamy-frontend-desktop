# AGENTS.md — Gloamy Frontend Desktop Engineering Protocol

Scope: [`gloamy-frontend-desktop`](https://github.com/averyfreeman/gloamy-frontend-desktop) (Tauri 2 Rust desktop shell + daemon sidecar manager).

---

## 1. Product Identity & Ecosystem Boundary

`gloamy-frontend-desktop` is the **Tauri 2 Rust host shell** for Gloamy Desktop. It bundles `gloamy-frontend-web` (pinned via the `ui/` git submodule) and manages a bundled `gloamy` backend sidecar binary over a same-user Unix control socket.

### Supported Platforms & Documentation Locale
- **Supported host targets:** `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, and `aarch64-apple-darwin` only.
- **Documentation language:** **English only** (`README.md`, `docs/desktop-app.md`, `docs/adr/`). Do not maintain localized `docs/i18n/` trees.

---

## 2. Mandatory Engineering Rules

1. **Submodule Pin Discipline:** Never patch files inside `ui/` from this repo. Make UI changes in `gloamy-frontend-web`, merge to `main`, and bump the `ui` submodule pointer explicitly. (`scripts/prepare-ui.sh` runs `git -C ui archive HEAD`.)
2. **Anti-Monolith Ceiling:** Keep Rust modules in `src-tauri/src/` under ~500 lines (`main.rs`, `manager.rs`, `socket.rs`).
3. **Sidecar Integrity:** `scripts/prepare-backend-sidecar.sh` must verify `SHA256SUMS` for downloaded `averyfreeman/gloamy-backend` release binaries or accept an explicit executable `GLOAMY_SIDECAR_PATH`.
4. **ADRs:** Record significant architectural decisions in `docs/adr/000X-<slug>.md`.

---

## 3. Golden Verification Command

Before committing or claiming work complete, run and pass:

```bash
./scripts/prepare-ui.sh test
cargo check --manifest-path src-tauri/Cargo.toml
```
