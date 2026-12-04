//! Unix control-socket client, loopback health probing, and desktop preferences I/O.

use crate::manager::{
    CONTROL_DIRECTORY_MODE, CONTROL_SOCKET_MODE, CONTROL_TIMEOUT, ControlRequest, ControlResponse,
    KEEP_RUNNING_DEFAULT, ProbeResult,
};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) fn control_socket_path() -> PathBuf {
    let uid = effective_uid();
    std::env::temp_dir()
        .join(format!("gloamy-{uid}"))
        .join("control.sock")
}

pub(crate) fn verify_control_path(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "daemon control socket has no parent directory".to_owned())?;
    let directory = fs::symlink_metadata(parent)
        .map_err(|error| format!("inspect daemon control directory: {error}"))?;
    if !directory.file_type().is_dir()
        || directory.uid() != effective_uid()
        || directory.permissions().mode() & 0o777 != CONTROL_DIRECTORY_MODE
    {
        return Err("daemon control directory failed ownership or permission checks".to_owned());
    }
    let socket = fs::symlink_metadata(path)
        .map_err(|error| format!("inspect daemon control socket: {error}"))?;
    if !socket.file_type().is_socket()
        || socket.uid() != effective_uid()
        || socket.permissions().mode() & 0o777 != CONTROL_SOCKET_MODE
    {
        return Err("daemon control socket failed ownership or permission checks".to_owned());
    }
    Ok(())
}

pub(crate) fn request_control(path: &Path, request: ControlRequest) -> std::io::Result<ControlResponse> {
    fs::symlink_metadata(path)?;
    verify_control_path(path).map_err(std::io::Error::other)?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(CONTROL_TIMEOUT))?;
    stream.set_write_timeout(Some(CONTROL_TIMEOUT))?;
    let mut message = serde_json::to_vec(&request).map_err(std::io::Error::other)?;
    message.push(b'\n');
    stream.write_all(&message)?;
    stream.shutdown(Shutdown::Write)?;
    let mut response = Vec::with_capacity(256);
    stream.read_to_end(&mut response)?;
    serde_json::from_slice(&response).map_err(std::io::Error::other)
}

pub(crate) fn is_socket_unavailable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound
            | std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::TimedOut
    )
}

pub(crate) fn local_socket_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let candidates = (host, port)
        .to_socket_addrs()
        .map_err(|error| format!("invalid gateway.host '{host}': {error}"))?;
    for candidate in candidates {
        let ip = candidate.ip();
        if is_supported_loopback(ip) {
            return Ok(candidate);
        }
        if ip.is_unspecified() {
            return Ok(SocketAddr::new(loopback_for(ip), port));
        }
    }
    Err(format!(
        "gateway.host '{host}' is not loopback or wildcard; the desktop app only connects to a local daemon"
    ))
}

pub(crate) fn loopback_for(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        IpAddr::V6(_) => IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
    }
}

pub(crate) fn is_supported_loopback(ip: IpAddr) -> bool {
    ip == IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        || ip == IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
}

pub(crate) fn probe_gloamy(address: &SocketAddr) -> Result<ProbeResult, String> {
    if address.port() == 0 {
        return Ok(ProbeResult::Unavailable);
    }
    let mut stream = match TcpStream::connect_timeout(address, Duration::from_millis(250)) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::AddrNotAvailable
            ) =>
        {
            return Ok(ProbeResult::Unavailable);
        }
        Err(error) => {
            return Err(format!(
                "could not probe configured daemon address: {error}"
            ));
        }
    };
    stream
        .set_read_timeout(Some(Duration::from_millis(750)))
        .map_err(|error| format!("configure local health probe: {error}"))?;
    stream
        .set_write_timeout(Some(Duration::from_millis(750)))
        .map_err(|error| format!("configure local health probe: {error}"))?;
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .map_err(|error| format!("send local health probe: {error}"))?;
    let mut response = Vec::new();
    let _ = stream.take(16 * 1024).read_to_end(&mut response);
    let response = String::from_utf8_lossy(&response);
    if response.starts_with("HTTP/1.1 200")
        && response.contains("\"status\":\"ok\"")
        && response.contains("\"paired\":")
    {
        Ok(ProbeResult::Gloamy)
    } else {
        Ok(ProbeResult::Occupied)
    }
}

pub(crate) fn http_base_url(address: SocketAddr) -> String {
    match address {
        SocketAddr::V4(address) => format!("http://{}:{}", address.ip(), address.port()),
        SocketAddr::V6(address) => format!("http://[{}]:{}", address.ip(), address.port()),
    }
}

pub(crate) fn validate_loopback_url(url: &str) -> Result<(), String> {
    let authority = url
        .strip_prefix("http://")
        .ok_or_else(|| "daemon reported a non-HTTP API address".to_owned())?;
    if authority.contains('/') {
        return Err("daemon reported an invalid API address".to_owned());
    }
    let address: SocketAddr = authority
        .parse()
        .map_err(|_| "daemon reported an invalid API address".to_owned())?;
    if !is_supported_loopback(address.ip()) || address.port() == 0 {
        return Err("desktop app requires the daemon API to use a loopback address".to_owned());
    }
    Ok(())
}

pub(crate) fn load_keep_running(path: &Path) -> Result<bool, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(KEEP_RUNNING_DEFAULT);
        }
        Err(error) => return Err(format!("inspect desktop preferences: {error}")),
    };
    if !metadata.file_type().is_file() || metadata.uid() != effective_uid() {
        return Err(
            "desktop preferences must be a regular file owned by the current user".to_owned(),
        );
    }
    if metadata.permissions().mode() & 0o777 != 0o600 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("restrict desktop preferences permissions: {error}"))?;
    }

    let bytes = fs::read(path).map_err(|error| format!("read desktop preferences: {error}"))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| "desktop preferences are invalid JSON".to_owned())?;
    Ok(value
        .get("keep_daemon_running")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(KEEP_RUNNING_DEFAULT))
}

pub(crate) fn save_keep_running(path: &Path, keep_running: bool) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "desktop preference path has no parent directory".to_owned())?;
    ensure_private_preferences_directory(parent)?;

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = path.with_file_name(format!(
        ".desktop-preferences-{}-{nonce}.tmp",
        std::process::id()
    ));
    let _ = fs::remove_file(&temporary);
    let bytes = serde_json::to_vec(&serde_json::json!({
        "keep_daemon_running": keep_running,
    }))
    .map_err(|error| format!("serialize desktop preferences: {error}"))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .map_err(|error| format!("write desktop preferences: {error}"))?;
    file.write_all(&bytes)
        .map_err(|error| format!("write desktop preferences: {error}"))?;
    file.sync_all()
        .map_err(|error| format!("flush desktop preferences: {error}"))?;
    fs::rename(&temporary, path).map_err(|error| format!("save desktop preferences: {error}"))?;
    Ok(())
}

pub(crate) fn ensure_private_preferences_directory(directory: &Path) -> Result<(), String> {
    fs::create_dir_all(directory)
        .map_err(|error| format!("create desktop preferences directory: {error}"))?;
    let metadata = fs::symlink_metadata(directory)
        .map_err(|error| format!("inspect desktop preferences directory: {error}"))?;
    if !metadata.file_type().is_dir() || metadata.uid() != effective_uid() {
        return Err("desktop preferences directory must be owned by the current user".to_owned());
    }
    fs::set_permissions(
        directory,
        fs::Permissions::from_mode(CONTROL_DIRECTORY_MODE),
    )
    .map_err(|error| format!("restrict desktop preferences directory: {error}"))?;
    let metadata = fs::symlink_metadata(directory)
        .map_err(|error| format!("verify desktop preferences directory: {error}"))?;
    if !metadata.file_type().is_dir()
        || metadata.uid() != effective_uid()
        || metadata.permissions().mode() & 0o777 != CONTROL_DIRECTORY_MODE
    {
        return Err(
            "desktop preferences directory failed ownership or permission checks".to_owned(),
        );
    }
    Ok(())
}

pub(crate) fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and returns the current process UID.
    unsafe { libc::geteuid() }
}

