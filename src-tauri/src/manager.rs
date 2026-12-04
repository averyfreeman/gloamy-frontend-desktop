use crate::socket::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

pub(crate) const CONTROL_DIRECTORY_MODE: u32 = 0o700;
pub(crate) const CONTROL_SOCKET_MODE: u32 = 0o600;
pub(crate) const KEEP_RUNNING_DEFAULT: bool = false;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(45);
pub(crate) const CONTROL_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum ControlRequest {
    Status,
    RequestPairingCode,
    Shutdown,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ControlResponse {
    ok: bool,
    ready: Option<bool>,
    api_base_url: Option<String>,
    desktop_managed: Option<bool>,
    gateway_version: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct DesktopInfo {
    gateway_host: String,
    gateway_port: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DesktopRuntime {
    pub ready: bool,
    pub api_base_url: Option<String>,
    pub desktop_managed: bool,
    pub gateway_version: Option<String>,
    pub error: Option<String>,
}

impl DesktopRuntime {
    fn unavailable(error: impl Into<String>) -> Self {
        Self {
            ready: false,
            api_base_url: None,
            desktop_managed: false,
            gateway_version: None,
            error: Some(error.into()),
        }
    }
}

pub struct DesktopState(pub std::sync::Mutex<DesktopManager>);

pub struct DesktopManager {
    binary: Option<PathBuf>,
    socket_path: PathBuf,
    preference_path: Option<PathBuf>,
    keep_running: bool,
    runtime: DesktopRuntime,
    child: Option<Child>,
    allow_exit: bool,
}

impl DesktopManager {
    pub fn initialize(app: &AppHandle) -> Result<Self, String> {
        let binary = resolve_daemon_binary(app)?;
        let preference_path = app
            .path()
            .app_config_dir()
            .map_err(|error| format!("cannot locate desktop preferences: {error}"))?
            .join("desktop-preferences.json");
        ensure_private_preferences_directory(
            preference_path
                .parent()
                .ok_or_else(|| "desktop preferences have no parent directory".to_owned())?,
        )?;
        let keep_running = load_keep_running(&preference_path)?;
        let socket_path = control_socket_path();

        let mut manager = Self {
            binary: Some(binary),
            socket_path,
            preference_path: Some(preference_path),
            keep_running,
            runtime: DesktopRuntime::unavailable("Starting Gloamy daemon…"),
            child: None,
            allow_exit: false,
        };
        manager.start_or_attach()?;
        Ok(manager)
    }

    pub fn unavailable(error: impl Into<String>) -> Self {
        Self {
            binary: None,
            socket_path: control_socket_path(),
            preference_path: None,
            keep_running: KEEP_RUNNING_DEFAULT,
            runtime: DesktopRuntime::unavailable(error),
            child: None,
            allow_exit: false,
        }
    }

    pub fn runtime(&mut self) -> DesktopRuntime {
        if let Ok(Some(response)) = self.request(ControlRequest::Status)
            && response.ok
            && response.ready == Some(true)
            && let Some(api_base_url) = response.api_base_url
        {
            if validate_loopback_url(&api_base_url).is_ok() {
                self.runtime = DesktopRuntime {
                    ready: true,
                    api_base_url: Some(api_base_url),
                    desktop_managed: response.desktop_managed.unwrap_or(false),
                    gateway_version: response.gateway_version,
                    error: None,
                };
                return self.runtime.clone();
            }
            self.runtime = DesktopRuntime::unavailable(
                "The daemon is bound to a non-loopback address that the desktop app cannot reach.",
            );
        }
        self.runtime.clone()
    }

    pub fn request_pairing_code(&mut self) -> Result<String, String> {
        let response = self
            .request(ControlRequest::RequestPairingCode)?
            .ok_or_else(|| "Gloamy daemon control socket is unavailable".to_owned())?;
        if !response.ok {
            return Err(response
                .error
                .unwrap_or_else(|| "pairing code request failed".to_owned()));
        }
        response
            .code
            .ok_or_else(|| "daemon returned no pairing code".to_owned())
    }

    pub fn keep_running(&self) -> bool {
        self.keep_running
    }

    pub fn set_keep_running(&mut self, keep_running: bool) -> Result<(), String> {
        let path = self
            .preference_path
            .as_ref()
            .ok_or_else(|| "desktop preferences are unavailable".to_owned())?;
        save_keep_running(path, keep_running)?;
        self.keep_running = keep_running;
        Ok(())
    }

    pub fn shutdown_on_exit(&self) -> bool {
        should_shutdown_managed_daemon(self.runtime.desktop_managed, self.keep_running)
    }

    pub fn begin_exit(&mut self) -> Result<(), String> {
        if !self.shutdown_on_exit() {
            return Ok(());
        }
        let response = self
            .request(ControlRequest::Shutdown)?
            .ok_or_else(|| "managed daemon control socket is unavailable".to_owned())?;
        if !response.ok {
            return Err(response
                .error
                .unwrap_or_else(|| "daemon rejected shutdown request".to_owned()));
        }

        let deadline = Instant::now() + Duration::from_secs(12);
        let mut stopped = false;
        while Instant::now() < deadline {
            match self.request(ControlRequest::Status) {
                Ok(Some(status)) if status.ok => thread::sleep(Duration::from_millis(100)),
                Ok(Some(_)) => return Err("managed daemon rejected its status request".to_owned()),
                Ok(None) if !self.socket_path.exists() => {
                    stopped = true;
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(100)),
                Err(error) => return Err(error),
            }
        }
        if !stopped {
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err("managed daemon did not stop within 12 seconds".to_owned());
        }
        if let Some(child) = self.child.as_mut() {
            let child_deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < child_deadline {
                if child
                    .try_wait()
                    .map_err(|error| format!("could not inspect stopped daemon: {error}"))?
                    .is_some()
                {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
        self.runtime.ready = false;
        self.allow_exit = true;
        Ok(())
    }

    pub fn allow_forced_exit(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.allow_exit = true;
    }

    pub fn exit_is_allowed(&self) -> bool {
        self.allow_exit || !self.shutdown_on_exit()
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.runtime.error = Some(error.into());
    }

    fn start_or_attach(&mut self) -> Result<(), String> {
        match self.request(ControlRequest::Status) {
            Ok(Some(response)) => match startup_action(Some(&response), None)? {
                StartupAction::AttachControlled => {
                    self.attach_control_status(response)?;
                    return Ok(());
                }
                StartupAction::WaitForExistingControl => {
                    let deadline = Instant::now() + STARTUP_TIMEOUT;
                    while Instant::now() < deadline {
                        if let Ok(Some(response)) = self.request(ControlRequest::Status) {
                            if response.ready == Some(true) {
                                self.attach_control_status(response)?;
                                return Ok(());
                            }
                        } else {
                            break;
                        }
                        thread::sleep(Duration::from_millis(150));
                    }
                    return Err(
                        "an existing Gloamy daemon did not become ready within 45 seconds"
                            .to_owned(),
                    );
                }
                _ => unreachable!("control status only permits controlled startup actions"),
            },
            Ok(None) => {}
            Err(error) => return Err(error),
        }

        let binary = self
            .binary
            .as_ref()
            .ok_or_else(|| "bundled daemon binary is unavailable".to_owned())?;
        let info = read_desktop_info(binary)?;
        let target = local_socket_addr(&info.gateway_host, info.gateway_port)?;

        match startup_action(None, Some(probe_gloamy(&target)?))? {
            StartupAction::AttachUnmanaged => {
                self.runtime = DesktopRuntime {
                    ready: true,
                    api_base_url: Some(http_base_url(target)),
                    desktop_managed: false,
                    gateway_version: None,
                    error: None,
                };
                return Ok(());
            }
            StartupAction::RejectConflict => {
                return Err(format!(
                    "Another service is using the configured Gloamy address {}. Stop it or change gateway.host/gateway.port.",
                    target
                ));
            }
            StartupAction::StartBundled => {}
            _ => unreachable!("HTTP probe only permits unmanaged startup actions"),
        }

        self.child = Some(
            Command::new(binary)
                .args(["daemon", "--desktop-managed"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| format!("could not start bundled Gloamy daemon: {error}"))?,
        );

        let deadline = Instant::now() + STARTUP_TIMEOUT;
        while Instant::now() < deadline {
            if let Ok(Some(response)) = self.request(ControlRequest::Status)
                && response.ready == Some(true)
            {
                self.attach_control_status(response)?;
                return Ok(());
            }

            if matches!(probe_gloamy(&target)?, ProbeResult::Occupied) {
                let _ = self.request(ControlRequest::Shutdown);
                return Err(format!(
                    "Another service is using the configured Gloamy address {}. The desktop-launched daemon was asked to stop.",
                    target
                ));
            }

            if let Some(child) = self.child.as_mut()
                && child
                    .try_wait()
                    .map_err(|error| format!("could not inspect daemon process: {error}"))?
                    .is_some()
            {
                return Err("bundled Gloamy daemon exited before it became ready".to_owned());
            }
            thread::sleep(Duration::from_millis(150));
        }

        let _ = self.request(ControlRequest::Shutdown);
        Err("Gloamy daemon did not become ready within 45 seconds".to_owned())
    }

    fn attach_control_status(&mut self, response: ControlResponse) -> Result<(), String> {
        if !response.ok || response.ready != Some(true) {
            return Err(response
                .error
                .unwrap_or_else(|| "Gloamy daemon is not ready".to_owned()));
        }
        let api_base_url = response
            .api_base_url
            .ok_or_else(|| "daemon control socket did not report an API address".to_owned())?;
        validate_loopback_url(&api_base_url)?;
        self.runtime = DesktopRuntime {
            ready: true,
            api_base_url: Some(api_base_url),
            desktop_managed: response.desktop_managed.unwrap_or(false),
            gateway_version: response.gateway_version,
            error: None,
        };
        Ok(())
    }

    fn request(&self, request: ControlRequest) -> Result<Option<ControlResponse>, String> {
        match request_control(&self.socket_path, request) {
            Ok(response) => Ok(Some(response)),
            Err(error) if is_socket_unavailable(&error) => Ok(None),
            Err(error) => Err(format!("daemon control request failed: {error}")),
        }
    }
}

pub fn should_shutdown_managed_daemon(desktop_managed: bool, keep_running: bool) -> bool {
    desktop_managed && !keep_running
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProbeResult {
    Gloamy,
    Occupied,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupAction {
    AttachControlled,
    WaitForExistingControl,
    AttachUnmanaged,
    StartBundled,
    RejectConflict,
}

fn startup_action(
    control_status: Option<&ControlResponse>,
    probe: Option<ProbeResult>,
) -> Result<StartupAction, String> {
    if let Some(status) = control_status {
        if !status.ok {
            return Err(status
                .error
                .clone()
                .unwrap_or_else(|| "daemon control status failed".to_owned()));
        }
        return Ok(if status.ready == Some(true) {
            StartupAction::AttachControlled
        } else {
            StartupAction::WaitForExistingControl
        });
    }

    match probe {
        Some(ProbeResult::Gloamy) => Ok(StartupAction::AttachUnmanaged),
        Some(ProbeResult::Occupied) => Ok(StartupAction::RejectConflict),
        Some(ProbeResult::Unavailable) => Ok(StartupAction::StartBundled),
        None => Err("daemon startup probe did not return a result".to_owned()),
    }
}

fn resolve_daemon_binary(app: &AppHandle) -> Result<PathBuf, String> {
    let packaged = app
        .path()
        .resource_dir()
        .map_err(|error| format!("cannot locate bundled resources: {error}"))?
        .join("gloamy");
    if packaged.is_file() {
        return Ok(packaged);
    }

    let development = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join("gloamy");
    if cfg!(debug_assertions) && development.is_file() {
        return Ok(development);
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("gloamy");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    if let Some(home) = std::env::var_os("HOME") {
        let cargo_bin = PathBuf::from(home).join(".cargo").join("bin").join("gloamy");
        if cargo_bin.is_file() {
            return Ok(cargo_bin);
        }
    }

    Err("bundled Gloamy daemon binary is missing".to_owned())
}

fn read_desktop_info(binary: &Path) -> Result<DesktopInfo, String> {
    let output = Command::new(binary)
        .arg("desktop-info")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| format!("could not read Gloamy configuration: {error}"))?;
    if !output.status.success() {
        return Err("bundled Gloamy could not load its configuration".to_owned());
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line.trim()).ok())
        .ok_or_else(|| "bundled Gloamy returned invalid desktop connection settings".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_is_limited_to_managed_daemons_when_keep_running_is_off() {
        assert!(should_shutdown_managed_daemon(true, false));
        assert!(!should_shutdown_managed_daemon(true, true));
        assert!(!should_shutdown_managed_daemon(false, false));
        assert!(!should_shutdown_managed_daemon(false, true));
    }

    #[test]
    fn keep_running_preference_defaults_off_and_persists() {
        let root =
            std::env::temp_dir().join(format!("gloamy-preferences-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let path = root.join("desktop-preferences.json");
        let stale_temp =
            root.join(format!(".desktop-preferences-{}.tmp", std::process::id()));
        fs::write(&stale_temp, b"stale").unwrap();

        assert!(!load_keep_running(&path).unwrap());
        save_keep_running(&path, true).unwrap();
        assert!(load_keep_running(&path).unwrap());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_local_or_wildcard_gateway_addresses_are_accepted() {
        assert_eq!(
            local_socket_addr("127.0.0.1", 42617).unwrap(),
            "127.0.0.1:42617".parse().unwrap()
        );
        assert_eq!(
            local_socket_addr("0.0.0.0", 42617).unwrap(),
            "127.0.0.1:42617".parse().unwrap()
        );
        assert!(local_socket_addr("192.0.2.4", 42617).is_err());
        assert!(local_socket_addr("127.0.0.2", 42617).is_err());
    }

    #[test]
    fn control_protocol_uses_only_fixed_operations() {
        let status = serde_json::to_value(ControlRequest::Status).unwrap();
        let code = serde_json::to_value(ControlRequest::RequestPairingCode).unwrap();
        let shutdown = serde_json::to_value(ControlRequest::Shutdown).unwrap();
        assert_eq!(status["op"], "status");
        assert_eq!(code["op"], "request_pairing_code");
        assert_eq!(shutdown["op"], "shutdown");
    }

    #[test]
    fn startup_attaches_or_starts_without_duplicating_a_daemon() {
        let managed = ControlResponse {
            ok: true,
            ready: Some(true),
            api_base_url: Some("http://127.0.0.1:42617".to_owned()),
            desktop_managed: Some(true),
            gateway_version: Some("0.2.2".to_owned()),
            code: None,
            error: None,
        };
        let starting = ControlResponse {
            ready: Some(false),
            ..managed.clone()
        };

        assert_eq!(
            startup_action(Some(&managed), None).unwrap(),
            StartupAction::AttachControlled
        );
        assert_eq!(
            startup_action(Some(&starting), None).unwrap(),
            StartupAction::WaitForExistingControl
        );
        assert_eq!(
            startup_action(None, Some(ProbeResult::Gloamy)).unwrap(),
            StartupAction::AttachUnmanaged
        );
        assert_eq!(
            startup_action(None, Some(ProbeResult::Unavailable)).unwrap(),
            StartupAction::StartBundled
        );
        assert_eq!(
            startup_action(None, Some(ProbeResult::Occupied)).unwrap(),
            StartupAction::RejectConflict
        );
    }

    #[test]
    fn legacy_control_status_without_gateway_version_is_supported() {
        let response: ControlResponse = serde_json::from_value(serde_json::json!({
            "ok": true,
            "ready": true,
            "api_base_url": "http://127.0.0.1:42617",
            "desktop_managed": false
        }))
        .unwrap();

        assert_eq!(response.gateway_version, None);
    }

    #[test]
    fn desktop_info_accepts_json_after_backend_startup_logs() {
        let root = std::env::temp_dir().join(format!(
            "gloamy-desktop-info-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let binary = root.join("gloamy");
        fs::write(
            &binary,
            r##"#!/bin/sh
printf '%s\n' '2026-11-15T13:08:30.619388Z  INFO gloamy::config::schema: Config loaded path=/home/example/.gloamy/config.toml source="default" initialized=false'
printf '%s\n' '{"gateway_host":"127.0.0.1","gateway_port":42617}'
"##,
        )
        .unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();

        let info = read_desktop_info(&binary).unwrap();

        assert_eq!(info.gateway_host, "127.0.0.1");
        assert_eq!(info.gateway_port, 42617);
        fs::remove_dir_all(root).unwrap();
    }
}
