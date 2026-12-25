//! Zero-dependency local Chrome DevTools Protocol (CDP) client for synchronizing Steam
//! `"LaunchOptions"` live when `steamwebhelper` is running (`#553`, ruling 80), plus Linux `/proc`
//! probes for live Steam client and per-`appid` running-game detection.
//!
//! # Why This Exists
//! When Steam is running in Desktop Mode, editing `userdata/*/config/localconfig.vdf` on disk is
//! ineffective because Steam holds `CUserLocalConfigStore` in memory and overwrites the file on
//! exit. On SteamOS (or whenever `.cef-enable-remote-debugging` is present), `steamwebhelper`
//! listens on `127.0.0.1:8080` and exposes `SteamClient.Apps.SetAppLaunchOptions` and
//! `appDetailsStore` inside the `"SharedJSContext"` (or `"SP"`) target.
//!
//! Because `Cargo.lock` carries zero HTTP/WebSocket/SHA-1 crates, this module speaks loopback
//! HTTP/1.1 (`GET /json`) and client-side RFC 6455 WebSocket text frames directly over
//! [`std::net::TcpStream`].

use crate::api::ApiError;
use crate::launch_options;
use crate::paths::EnginePaths;
use crate::recipes::StoreKey;
use crate::runs::{parse_run_record, RunRecord};
use crate::state::runs_dir;
use crate::store::Store;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

/// Default local Steam CEF remote-debugging socket (`steamwebhelper`).
pub const DEFAULT_CEF_ADDR: &str = "127.0.0.1:8080";

/// Bounded connect/read/write timeout for loopback Steam CEF operations.
pub const DEFAULT_CEF_TIMEOUT: Duration = Duration::from_millis(900);

/// Sentinel file read by Steam on startup to enable `--remote-debugging-port=8080`.
pub const CEF_SENTINEL_FILENAME: &str = ".cef-enable-remote-debugging";

const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const CLIENT_WS_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const CLIENT_MASK: [u8; 4] = [0x37, 0xFA, 0x21, 0x3D];
const MAX_HTTP_RESPONSE_BYTES: usize = 512 * 1024;
const MAX_WS_PAYLOAD_BYTES: usize = 512 * 1024;

#[derive(Debug, Deserialize)]
struct CefTarget {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default, rename = "type")]
    target_type: String,
    #[serde(default, rename = "webSocketDebuggerUrl")]
    ws_url: String,
}

#[derive(Debug, Deserialize)]
struct EvalResult {
    ok: bool,
    #[serde(default)]
    cur: String,
    #[serde(default)]
    err: String,
}

/// Outcome of synchronizing `flat3d-run %command%` into Steam for `appid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteamSyncOutcome {
    /// Updated (or confirmed) live in the running Steam client over loopback CEF.
    UpdatedLive,
    /// Updated (or confirmed) on disk in `localconfig.vdf` while Steam was closed.
    UpdatedOfflineVdf,
    /// Steam is currently running without CEF remote debugging enabled; `.cef-enable-remote-debugging`
    /// was created best-effort so restarting Steam once enables live sync.
    NeedsSteamRestart,
}

/// Synchronizes `flat3d-run` wrapper attachment (`add == true`) or removal (`add == false`) for
/// `appid` against running Steam (via CEF) or offline `localconfig.vdf`.
pub fn sync_steam_launch_options(
    paths: &EnginePaths,
    appid: u32,
    add: bool,
) -> Result<SteamSyncOutcome, ApiError> {
    let wrapper = paths.wrapper_bin().to_string_lossy().into_owned();
    if sync_launch_options_via_cef_at(
        DEFAULT_CEF_ADDR,
        DEFAULT_CEF_TIMEOUT,
        appid,
        add,
        &paths.data,
        &wrapper,
    )
    .is_ok()
    {
        return Ok(SteamSyncOutcome::UpdatedLive);
    }

    if is_steam_running(paths) {
        ensure_cef_debugging_sentinel(paths);
        return Ok(SteamSyncOutcome::NeedsSteamRestart);
    }

    let key = StoreKey::Steam(appid);
    if add {
        super::STEAM_STORE.add_wrapper(paths, &key)?;
    } else {
        super::STEAM_STORE.remove_wrapper(paths, &key)?;
    }
    Ok(SteamSyncOutcome::UpdatedOfflineVdf)
}

/// Best-effort creation of `.cef-enable-remote-debugging` under `<HOME>/.local/share/Steam` and
/// `<HOME>/.steam/steam` (when those directories exist) so future Desktop Mode Steam launches
/// expose `127.0.0.1:8080` automatically.
pub fn ensure_cef_debugging_sentinel(paths: &EnginePaths) {
    for rel in [super::DEFAULT_STEAM_ROOT, ".steam/steam"] {
        let dir = paths.home.join(rel);
        if dir.is_dir() {
            let sentinel = dir.join(CEF_SENTINEL_FILENAME);
            if !sentinel.exists() {
                let _ = fs::write(&sentinel, b"");
            }
        }
    }
}

/// Returns `true` when the user's Steam client process is currently alive on this Linux host.
pub fn is_steam_running(paths: &EnginePaths) -> bool {
    for rel in [".steam/steam.pid", ".local/share/Steam/steam.pid"] {
        let pid_file = paths.home.join(rel);
        if let Ok(text) = fs::read_to_string(pid_file) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                if pid > 0 && proc_comm_is_steam(pid) {
                    return true;
                }
            }
        }
    }
    false
}

fn proc_comm_is_steam(pid: u32) -> bool {
    let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) else {
        return false;
    };
    let name = comm.trim();
    name == "steam" || name == "steamwebhelper"
}

/// Returns the set of Steam `appid`s currently running on this Linux host by unioning:
/// 1. Live `flat3d-run` session records under `<state_dir>/runs/run-*.txt`, and
/// 2. Same-user processes in `/proc/[0-9]*/environ` carrying `SteamAppId=<appid>` (excluding this
///    process and the Steam client itself), so unwrapped game launches are also detected and never
///    have their proxy DLLs unlinked mid-game.
pub fn running_steam_appids(paths: &EnginePaths) -> BTreeSet<u32> {
    running_steam_appids_in(paths, Path::new("/proc"), std::process::id())
}

/// Testable implementation of [`running_steam_appids`] scanning a caller-supplied `proc_root`.
pub fn running_steam_appids_in(
    paths: &EnginePaths,
    proc_root: &Path,
    self_pid: u32,
) -> BTreeSet<u32> {
    let mut active = BTreeSet::new();
    let rdir = runs_dir(&paths.state_dir.to_string_lossy());
    if let Ok(entries) = fs::read_dir(rdir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("run-") || !name.ends_with(".txt") {
                continue;
            }
            if let Ok(text) = fs::read_to_string(entry.path()) {
                if let Some(RunRecord { appid, pid, .. }) = parse_run_record(&text) {
                    if appid > 0 && pid > 0 && proc_root.join(pid.to_string()).exists() {
                        active.insert(appid);
                    }
                }
            }
        }
    }

    let Ok(proc_entries) = fs::read_dir(proc_root) else {
        return active;
    };
    for entry in proc_entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == 0 || pid == self_pid {
            continue;
        }
        let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if comm == "steam" || comm == "steamwebhelper" {
            continue;
        }
        let Ok(environ) = fs::read(entry.path().join("environ")) else {
            continue;
        };
        for var in environ.split(|&b| b == 0) {
            if let Some(val) = var.strip_prefix(b"SteamAppId=") {
                if let Ok(s) = std::str::from_utf8(val) {
                    if let Ok(appid) = s.trim().parse::<u32>() {
                        if appid > 0 {
                            active.insert(appid);
                        }
                    }
                }
            }
        }
    }
    active
}

/// Synchronizes `appid`'s Steam launch options against a specific loopback CEF endpoint `addr`.
pub fn sync_launch_options_via_cef_at(
    addr: &str,
    timeout: Duration,
    appid: u32,
    add: bool,
    data_dir: &Path,
    wrapper_abs: &str,
) -> Result<String, String> {
    let sock: SocketAddr = addr
        .parse()
        .map_err(|e| format!("invalid CEF address {addr}: {e}"))?;
    let targets = fetch_cef_targets(sock, timeout)?;
    let ws_path = select_steam_ws_path(&targets)
        .ok_or_else(|| "no SharedJSContext/SP target exposed on Steam CEF".to_string())?;

    let mut ws = connect_ws(sock, &ws_path, timeout)?;

    let read_expr = format!(
        "(async () => {{ \
            if (typeof SteamClient === 'undefined' || !SteamClient.Apps || typeof SteamClient.Apps.SetAppLaunchOptions !== 'function') {{ \
                return {{ ok: false, err: 'SteamClient unavailable' }}; \
            }} \
            let d = null; \
            if (typeof SteamClient.Apps.RegisterForAppDetails === 'function') {{ \
                d = await new Promise((res) => {{ \
                    let done = false; \
                    const h = SteamClient.Apps.RegisterForAppDetails({appid}, (det) => {{ \
                        if (!done && det) {{ \
                            done = true; \
                            try {{ h.unregister(); }} catch (_) {{}} \
                            res(det); \
                        }} \
                    }}); \
                    setTimeout(() => {{ \
                        if (!done) {{ \
                            done = true; \
                            try {{ h.unregister(); }} catch (_) {{}} \
                            res(null); \
                        }} \
                    }}, 700); \
                }}); \
            }} \
            if (!d && typeof appDetailsStore !== 'undefined' && typeof appDetailsStore.RequestAppDetails === 'function') {{ \
                await appDetailsStore.RequestAppDetails({appid}); \
                d = appDetailsStore.GetAppDetails({appid}); \
            }} \
            if (!d || typeof d.strLaunchOptions !== 'string') {{ \
                return {{ ok: false, err: 'app details unavailable' }}; \
            }} \
            return {{ ok: true, cur: d.strLaunchOptions }}; \
        }})()"
    );
    let val = cdp_eval(&mut ws, 1, &read_expr)?;
    let parsed: EvalResult =
        serde_json::from_value(val).map_err(|e| format!("bad CEF read payload: {e}"))?;
    if !parsed.ok {
        return Err(if parsed.err.is_empty() {
            "SteamClient unavailable in CEF target".into()
        } else {
            parsed.err
        });
    }

    let next = if add {
        let applied = launch_options::add_wrapper_at(&parsed.cur, wrapper_abs);
        if applied != parsed.cur || !launch_options::has_wrapper(&parsed.cur) {
            launch_options::save_record(data_dir, appid, &parsed.cur, &applied)
                .map_err(|e| format!("{}: {}", e.code, e.message))?;
        }
        applied
    } else {
        launch_options::remove_wrapper(&parsed.cur)
    };

    if next != parsed.cur {
        let next_json = serde_json::to_string(&next).map_err(|e| e.to_string())?;
        let write_expr = format!(
            "(async () => {{ \
                await SteamClient.Apps.SetAppLaunchOptions({appid}, {next_json}); \
                return true; \
            }})()"
        );
        let _ = cdp_eval(&mut ws, 2, &write_expr)?;
    }

    let _ = write_ws_frame(&mut ws, 0x8, &[]);
    Ok(next)
}

fn fetch_cef_targets(sock: SocketAddr, timeout: Duration) -> Result<Vec<CefTarget>, String> {
    let mut stream =
        TcpStream::connect_timeout(&sock, timeout).map_err(|e| format!("CEF connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!(
        "GET /json HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        sock
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("CEF write /json: {e}"))?;

    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if raw.len() + n > MAX_HTTP_RESPONSE_BYTES {
                    return Err("CEF /json response exceeded 512 KiB".into());
                }
                raw.extend_from_slice(&buf[..n]);
                if expected_total.is_none() {
                    if let Some(split) = find_header_end(&raw) {
                        if let Ok(hdr_str) = std::str::from_utf8(&raw[..split]) {
                            for line in hdr_str.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        if let Ok(cl) = v.trim().parse::<usize>() {
                                            expected_total = Some(split + 4 + cl);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(total) = expected_total {
                    if raw.len() >= total {
                        raw.truncate(total);
                        break;
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) && find_header_end(&raw).is_some() =>
            {
                break;
            }
            Err(e) => return Err(format!("CEF read /json: {e}")),
        }
    }

    let split =
        find_header_end(&raw).ok_or_else(|| "malformed HTTP response from CEF".to_string())?;
    let header = std::str::from_utf8(&raw[..split]).map_err(|_| "non-UTF-8 CEF HTTP header")?;
    if !header.starts_with("HTTP/1.1 200") && !header.starts_with("HTTP/1.0 200") {
        return Err(format!(
            "CEF /json HTTP error: {}",
            header.lines().next().unwrap_or("")
        ));
    }
    let body = if header.lines().any(|l| {
        l.to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
    }) {
        decode_chunked(&raw[split + 4..])?
    } else {
        raw[split + 4..].to_vec()
    };
    serde_json::from_slice(&body).map_err(|e| format!("CEF /json JSON parse: {e}"))
}

fn select_steam_ws_path(targets: &[CefTarget]) -> Option<String> {
    let pick = targets
        .iter()
        .find(|t| t.title == "SharedJSContext" && !t.ws_url.is_empty())
        .or_else(|| {
            targets
                .iter()
                .find(|t| t.title == "SP" && !t.ws_url.is_empty())
        })
        .or_else(|| {
            targets.iter().find(|t| {
                t.target_type == "page"
                    && t.url.starts_with("https://steamloopback.host/")
                    && !t.ws_url.is_empty()
            })
        })?;
    ws_path_from_url(&pick.ws_url)
}

fn ws_path_from_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("ws://")
        .or_else(|| url.strip_prefix("wss://"))?;
    let slash = rest.find('/')?;
    Some(rest[slash..].to_string())
}

fn connect_ws(sock: SocketAddr, path: &str, timeout: Duration) -> Result<TcpStream, String> {
    let mut stream =
        TcpStream::connect_timeout(&sock, timeout).map_err(|e| format!("WS connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {sock}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {CLIENT_WS_KEY}\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("WS handshake write: {e}"))?;

    let mut hdr = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while find_header_end(&hdr).is_none() {
        if hdr.len() >= 16 * 1024 {
            return Err("WS handshake header too large".into());
        }
        let n = stream
            .read(&mut byte)
            .map_err(|e| format!("WS handshake read: {e}"))?;
        if n == 0 {
            return Err("WS handshake EOF".into());
        }
        hdr.push(byte[0]);
    }

    let text = std::str::from_utf8(&hdr).map_err(|_| "non-UTF-8 WS handshake")?;
    let first = text.lines().next().unwrap_or("").trim();
    let is_101 = first == "HTTP/1.1 101"
        || first.starts_with("HTTP/1.1 101 ")
        || first == "HTTP/1.0 101"
        || first.starts_with("HTTP/1.0 101 ");
    if !is_101 {
        return Err(format!("WS upgrade rejected: {first}"));
    }
    let expected_accept = websocket_accept(CLIENT_WS_KEY);
    let accept_ok = text.lines().any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("Sec-WebSocket-Accept") && v.trim() == expected_accept
        })
    });
    if !accept_ok {
        return Err("WS upgrade missing valid Sec-WebSocket-Accept".into());
    }
    Ok(stream)
}

fn cdp_eval(stream: &mut TcpStream, id: u64, expression: &str) -> Result<Value, String> {
    let msg = serde_json::json!({
        "id": id,
        "method": "Runtime.evaluate",
        "params": {
            "expression": expression,
            "awaitPromise": true,
            "returnByValue": true
        }
    });
    let text = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
    write_ws_frame(stream, 0x1, text.as_bytes())?;

    for _ in 0..32 {
        let (opcode, payload) = read_ws_frame(stream)?;
        match opcode {
            0x1 => {
                let v: Value = serde_json::from_slice(&payload)
                    .map_err(|e| format!("CDP JSON decode: {e}"))?;
                if v.get("id").and_then(Value::as_u64) != Some(id) {
                    continue;
                }
                if let Some(err) = v.get("error") {
                    return Err(format!("CDP error: {err}"));
                }
                if let Some(exc) = v.pointer("/result/exceptionDetails") {
                    return Err(format!("CDP JS exception: {exc}"));
                }
                return Ok(v
                    .pointer("/result/result/value")
                    .cloned()
                    .unwrap_or(Value::Null));
            }
            0x8 => return Err("WS closed by peer".into()),
            0x9 => write_ws_frame(stream, 0xA, &payload)?,
            _ => continue,
        }
    }
    Err("CDP response not received within 32 frames".into())
}

fn write_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.push(0x80 | (opcode & 0x0F));
    if payload.len() < 126 {
        frame.push(0x80 | (payload.len() as u8));
    } else if payload.len() <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(&CLIENT_MASK);
    for (i, &b) in payload.iter().enumerate() {
        frame.push(b ^ CLIENT_MASK[i & 3]);
    }
    stream
        .write_all(&frame)
        .map_err(|e| format!("WS frame write: {e}"))
}

fn read_ws_frame(stream: &mut TcpStream) -> Result<(u8, Vec<u8>), String> {
    let mut head = [0u8; 2];
    stream
        .read_exact(&mut head)
        .map_err(|e| format!("WS frame read: {e}"))?;
    let opcode = head[0] & 0x0F;
    let masked = (head[1] & 0x80) != 0;
    let len = match head[1] & 0x7F {
        126 => {
            let mut b = [0u8; 2];
            stream
                .read_exact(&mut b)
                .map_err(|e| format!("WS len16: {e}"))?;
            u16::from_be_bytes(b) as usize
        }
        127 => {
            let mut b = [0u8; 8];
            stream
                .read_exact(&mut b)
                .map_err(|e| format!("WS len64: {e}"))?;
            usize::try_from(u64::from_be_bytes(b)).map_err(|_| "WS payload too large")?
        }
        n => n as usize,
    };
    if len > MAX_WS_PAYLOAD_BYTES {
        return Err("WS frame exceeded 512 KiB".into());
    }
    let mut mask = [0u8; 4];
    if masked {
        stream
            .read_exact(&mut mask)
            .map_err(|e| format!("WS mask: {e}"))?;
    }
    let mut payload = vec![0u8; len];
    stream
        .read_exact(&mut payload)
        .map_err(|e| format!("WS payload: {e}"))?;
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
    }
    Ok((opcode, payload))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn decode_chunked(mut src: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let crlf = src
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| "malformed chunk header".to_string())?;
        let size_hex = std::str::from_utf8(&src[..crlf])
            .map_err(|_| "non-UTF-8 chunk size")?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_hex, 16).map_err(|_| "invalid hex chunk size")?;
        src = &src[crlf + 2..];
        if size == 0 {
            break;
        }
        if src.len() < size + 2 {
            return Err("truncated HTTP chunk".into());
        }
        out.extend_from_slice(&src[..size]);
        src = &src[size + 2..];
    }
    Ok(out)
}

/// Computes RFC 6455 `Sec-WebSocket-Accept = Base64(SHA-1(key + WS_GUID))` without external crates.
pub fn websocket_accept(key: &str) -> String {
    let mut input = Vec::with_capacity(key.len() + WS_GUID.len());
    input.extend_from_slice(key.as_bytes());
    input.extend_from_slice(WS_GUID);
    base64_encode(&sha1(&input))
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[test]
    fn rfc6455_accept_vector_matches_spec() {
        assert_eq!(
            websocket_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn cef_sync_selects_shared_js_context_awaits_details_and_preserves_existing_flags() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let written_opts: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let written_clone = Arc::clone(&written_opts);

        let server = thread::spawn(move || {
            // Connection 1: HTTP GET /json returning popup + SharedJSContext
            let (mut s1, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = s1.read(&mut req_buf).unwrap();
            let body = format!(
                r#"[
                    {{"title":"Games Root Menu","type":"page","url":"about:blank","webSocketDebuggerUrl":"ws://{addr}/devtools/page/menu"}},
                    {{"title":"SharedJSContext","type":"page","url":"https://steamloopback.host/index.html","webSocketDebuggerUrl":"ws://{addr}/devtools/page/shared"}}
                ]"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            s1.write_all(resp.as_bytes()).unwrap();
            drop(s1);

            // Connection 2: WebSocket upgrade + 2 CDP Runtime.evaluate calls
            let (mut s2, _) = listener.accept().unwrap();
            let mut hs = [0u8; 1024];
            let n = s2.read(&mut hs).unwrap();
            let hs_str = std::str::from_utf8(&hs[..n]).unwrap();
            assert!(hs_str.starts_with("GET /devtools/page/shared HTTP/1.1"));
            let accept = websocket_accept(CLIENT_WS_KEY);
            // Chromium / Steam CEF omits the "Switching Protocols" reason phrase on 101 responses.
            let upgrade = format!(
                "HTTP/1.1 101\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            s2.write_all(upgrade.as_bytes()).unwrap();

            // Frame 1: read current launch options
            let (op1, p1) = read_ws_frame(&mut s2).unwrap();
            assert_eq!(op1, 1);
            let m1: Value = serde_json::from_slice(&p1).unwrap();
            assert_eq!(m1["id"], 1);
            let r1 = serde_json::json!({
                "id": 1,
                "result": { "result": { "value": { "ok": true, "cur": "FSR4_UPGRADE=1 %command% -nolauncher" } } }
            });
            let r1_bytes = serde_json::to_vec(&r1).unwrap();
            let mut f1 = vec![0x81];
            f1.push(r1_bytes.len() as u8);
            f1.extend_from_slice(&r1_bytes);
            s2.write_all(&f1).unwrap();

            // Frame 2: SetAppLaunchOptions
            let (op2, p2) = read_ws_frame(&mut s2).unwrap();
            assert_eq!(op2, 1);
            let m2: Value = serde_json::from_slice(&p2).unwrap();
            assert_eq!(m2["id"], 2);
            let expr = m2["params"]["expression"].as_str().unwrap().to_string();
            *written_clone.lock().unwrap() = Some(expr);
            let r2 = serde_json::json!({
                "id": 2,
                "result": { "result": { "value": true } }
            });
            let r2_bytes = serde_json::to_vec(&r2).unwrap();
            let mut f2 = vec![0x81, r2_bytes.len() as u8];
            f2.extend_from_slice(&r2_bytes);
            s2.write_all(&f2).unwrap();
        });

        let tmp = std::env::temp_dir().join(format!("flat3d-cef-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let applied = sync_launch_options_via_cef_at(
            &addr.to_string(),
            Duration::from_secs(2),
            3280350,
            true,
            &tmp,
            "/opt/bin/flat3d-run",
        )
        .unwrap();
        server.join().unwrap();

        assert_eq!(
            applied,
            "FSR4_UPGRADE=1 /opt/bin/flat3d-run %command% -nolauncher"
        );
        let expr = written_opts.lock().unwrap().clone().unwrap();
        assert!(expr.contains("SetAppLaunchOptions(3280350,"));
        assert!(expr.contains("/opt/bin/flat3d-run %command% -nolauncher"));
        let rec = launch_options::read_record(&tmp, 3280350).unwrap().unwrap();
        assert_eq!(rec.before, "FSR4_UPGRADE=1 %command% -nolauncher");
        assert_eq!(rec.applied, applied);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn running_steam_appids_unions_run_records_and_proc_environ() {
        let tmp = std::env::temp_dir().join(format!("flat3d-proc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let proc_dir = tmp.join("proc");
        fs::create_dir_all(proc_dir.join("400")).unwrap();
        fs::write(proc_dir.join("400/comm"), "wine64-preloader\n").unwrap();
        fs::write(
            proc_dir.join("400/environ"),
            b"PATH=/usr/bin\0SteamAppId=3280350\0WINEDLLOVERRIDES=version=n,b\0",
        )
        .unwrap();

        fs::create_dir_all(proc_dir.join("500")).unwrap();
        fs::write(proc_dir.join("500/comm"), "steam\n").unwrap();
        fs::write(proc_dir.join("500/environ"), b"SteamAppId=769\0").unwrap();

        fs::create_dir_all(proc_dir.join("600")).unwrap();
        fs::write(proc_dir.join("600/comm"), "reaper\n").unwrap();

        let env = std::collections::BTreeMap::from([
            (
                "HOME".into(),
                tmp.join("home").to_string_lossy().into_owned(),
            ),
            (
                "XDG_RUNTIME_DIR".into(),
                tmp.join("run").to_string_lossy().into_owned(),
            ),
        ]);
        let paths = EnginePaths::from_env(&env, 1000).unwrap();
        let rdir = runs_dir(&paths.state_dir.to_string_lossy());
        fs::create_dir_all(&rdir).unwrap();
        fs::write(
            Path::new(&rdir).join("run-600.txt"),
            "flat3d-run 1\nappid\t2651280\npid\t600\nmode\t3d\n",
        )
        .unwrap();

        let running = running_steam_appids_in(&paths, &proc_dir, 999);
        assert_eq!(running, BTreeSet::from([2651280, 3280350]));
        let _ = fs::remove_dir_all(&tmp);
    }
}
