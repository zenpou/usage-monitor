//! Fetches Codex rate limits by talking JSON lines to `codex.exe app-server`.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_LINE: usize = 1024 * 1024;
const MAX_INVALID_LINES: u32 = 32;
const MAX_MESSAGES: u32 = 2000;
const REAP_GRACE: Duration = Duration::from_secs(2);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const CLEARED_ENV: &[&str] = &[
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "OPENAI_BASE_URL",
    "OPENAI_API_BASE",
    "OPENAI_ORG_ID",
    "OPENAI_PROJECT",
    "CODEX_REFRESH_TOKEN_URL_OVERRIDE",
    "CODEX_SQLITE_HOME",
];

enum Msg {
    Value(Value),
    Fail,
}

enum LineRead {
    Line,
    Eof,
    TooLong,
}

/// Kills and reaps the child on every exit path.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let until = Instant::now() + REAP_GRACE;
        loop {
            match self.0.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => {
                    if Instant::now() >= until {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}

pub fn fetch(exe: &Path, home: &Path) -> Option<Value> {
    if !exe.is_absolute() || !home.is_absolute() || !exe.is_file() {
        return None;
    }
    fs::create_dir_all(home).ok()?;
    let deadline = Instant::now() + TIMEOUT;

    let mut cmd = Command::new(exe);
    crate::platform::prepare(&mut cmd, exe);
    cmd.arg("app-server")
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in CLEARED_ENV {
        cmd.env_remove(key);
    }
    cmd.env("CODEX_HOME", home);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut guard = ChildGuard(cmd.spawn().ok()?);
    let stdin = guard.0.stdin.take();
    let stdout = guard.0.stdout.take();
    let (mut stdin, stdout) = (stdin?, stdout?);

    let (tx, rx) = mpsc::sync_channel::<Msg>(64);
    // The reader is intentionally detached: it ends when the killed child closes
    // its pipe, and we never join it so a stuck read cannot block us.
    std::thread::Builder::new()
        .name("codex-reader".into())
        .spawn(move || read_loop(stdout, tx))
        .ok()?;

    run_session(&mut stdin, &rx, deadline)
}

fn run_session(stdin: &mut ChildStdin, rx: &Receiver<Msg>, deadline: Instant) -> Option<Value> {
    send(
        stdin,
        &json!({
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": {
                    "name": "usage_monitor",
                    "title": "Usage Monitor",
                    "version": "0.1.0"
                }
            }
        }),
    )?;
    let init = wait_for_response(rx, 1, deadline)?;
    if init.get("error").is_some() || init.get("result").is_none() {
        return None;
    }

    send(stdin, &json!({ "method": "initialized" }))?;
    send(
        stdin,
        &json!({ "id": 2, "method": "account/rateLimits/read" }),
    )?;

    let resp = wait_for_response(rx, 2, deadline)?;
    extract_rate_limits(&resp)
}

fn send(stdin: &mut ChildStdin, msg: &Value) -> Option<()> {
    let mut line = serde_json::to_vec(msg).ok()?;
    line.push(b'\n');
    stdin.write_all(&line).ok()?;
    stdin.flush().ok()
}

fn wait_for_response(rx: &Receiver<Msg>, id: u64, deadline: Instant) -> Option<Value> {
    let mut seen = 0u32;
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        match rx.recv_timeout(remaining) {
            Ok(Msg::Value(v)) => {
                seen += 1;
                if seen > MAX_MESSAGES {
                    return None;
                }
                if is_response(&v, id) {
                    return Some(v);
                }
            }
            Ok(Msg::Fail) | Err(_) => return None,
        }
    }
}

fn is_response(v: &Value, id: u64) -> bool {
    v.get("method").is_none() && v.get("id").and_then(Value::as_u64) == Some(id)
}

fn read_loop(stdout: ChildStdout, tx: SyncSender<Msg>) {
    let mut reader = BufReader::with_capacity(8192, stdout);
    let mut buf = Vec::new();
    let mut invalid = 0u32;
    loop {
        buf.clear();
        match read_line_capped(&mut reader, &mut buf, MAX_LINE) {
            Ok(LineRead::Line) => {
                let line = buf.trim_ascii();
                if line.is_empty() {
                    continue;
                }
                match serde_json::from_slice::<Value>(line) {
                    Ok(v) => {
                        if tx.send(Msg::Value(v)).is_err() {
                            return;
                        }
                    }
                    Err(_) => {
                        invalid += 1;
                        if invalid > MAX_INVALID_LINES {
                            let _ = tx.send(Msg::Fail);
                            return;
                        }
                    }
                }
            }
            Ok(LineRead::Eof) => return,
            Ok(LineRead::TooLong) | Err(_) => {
                let _ = tx.send(Msg::Fail);
                return;
            }
        }
    }
}

/// Reads one newline-terminated line into `buf`, never holding more than `cap` bytes.
fn read_line_capped<R: BufRead>(r: &mut R, buf: &mut Vec<u8>, cap: usize) -> io::Result<LineRead> {
    loop {
        let available = match r.fill_buf() {
            Ok(a) => a,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            return Ok(if buf.is_empty() {
                LineRead::Eof
            } else {
                LineRead::Line
            });
        }
        let (take, found) = match available.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (available.len(), false),
        };
        if buf.len() + take > cap {
            return Ok(LineRead::TooLong);
        }
        buf.extend_from_slice(&available[..take]);
        r.consume(take);
        if found {
            return Ok(LineRead::Line);
        }
    }
}

fn extract_rate_limits(resp: &Value) -> Option<Value> {
    if resp.get("error").is_some() {
        return None;
    }
    let limits = resp.get("result")?.get("rateLimits")?.as_object()?;
    let primary = limits.get("primary").map_or(Value::Null, sanitize_window);
    let secondary = limits.get("secondary").map_or(Value::Null, sanitize_window);
    if primary.is_null() && secondary.is_null() {
        return None;
    }
    Some(json!({ "primary": primary, "secondary": secondary }))
}

fn sanitize_window(v: &Value) -> Value {
    let Some(o) = v.as_object() else {
        return Value::Null;
    };
    let num = |k: &str| o.get(k).filter(|n| n.is_number()).cloned();
    let Some(used) = num("usedPercent") else {
        return Value::Null;
    };
    json!({
        "usedPercent": used,
        "resetsAt": num("resetsAt").unwrap_or(Value::Null),
        "windowDurationMins": num("windowDurationMins").unwrap_or(Value::Null),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn parse(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn extracts_and_strips_extra_keys() {
        let resp = parse(
            r#"{"id":2,"result":{"rateLimits":{
                "limitId":"codex","planType":"pro","token":"secret",
                "credits":{"balance":"5"},
                "primary":{"usedPercent":12.5,"windowDurationMins":300,"resetsAt":1700000000,"extra":1},
                "secondary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":1700500000}
            }}}"#,
        );
        let out = extract_rate_limits(&resp).unwrap();
        assert_eq!(
            out,
            parse(
                r#"{"primary":{"usedPercent":12.5,"resetsAt":1700000000,"windowDurationMins":300},
                    "secondary":{"usedPercent":40,"resetsAt":1700500000,"windowDurationMins":10080}}"#
            )
        );
    }

    #[test]
    fn missing_optional_fields_become_null() {
        let resp = parse(
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":1},"secondary":null}}}"#,
        );
        let out = extract_rate_limits(&resp).unwrap();
        assert_eq!(out["primary"]["resetsAt"], Value::Null);
        assert_eq!(out["primary"]["windowDurationMins"], Value::Null);
        assert_eq!(out["secondary"], Value::Null);
    }

    #[test]
    fn rejects_bad_shapes() {
        assert!(
            extract_rate_limits(&parse(r#"{"id":2,"error":{"code":-1,"message":"x"}}"#)).is_none()
        );
        assert!(extract_rate_limits(&parse(r#"{"id":2,"result":{}}"#)).is_none());
        assert!(extract_rate_limits(&parse(r#"{"id":2,"result":{"rateLimits":[]}}"#)).is_none());
        assert!(
            extract_rate_limits(&parse(
                r#"{"id":2,"result":{"rateLimits":{"primary":null,"secondary":null}}}"#
            ))
            .is_none()
        );
        assert!(
            extract_rate_limits(&parse(
                r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":"high"},"secondary":5}}}"#
            ))
            .is_none()
        );
    }

    #[test]
    fn non_numeric_optional_fields_are_dropped() {
        let resp = parse(
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":3,"resetsAt":"soon","windowDurationMins":{}}}}}"#,
        );
        let out = extract_rate_limits(&resp).unwrap();
        assert_eq!(out["primary"]["resetsAt"], Value::Null);
        assert_eq!(out["primary"]["windowDurationMins"], Value::Null);
    }

    #[test]
    fn response_matching_ignores_notifications_and_requests() {
        assert!(is_response(&parse(r#"{"id":1,"result":{}}"#), 1));
        assert!(!is_response(&parse(r#"{"id":2,"result":{}}"#), 1));
        assert!(!is_response(
            &parse(r#"{"method":"account/updated","params":{}}"#),
            1
        ));
        assert!(!is_response(
            &parse(r#"{"id":1,"method":"server/request"}"#),
            1
        ));
        assert!(!is_response(&parse(r#"{"id":"1","result":{}}"#), 1));
    }

    #[test]
    fn line_reader_splits_lines() {
        let mut r = Cursor::new(b"abc\ndef\nlast".to_vec());
        let mut buf = Vec::new();
        assert!(matches!(
            read_line_capped(&mut r, &mut buf, 64).unwrap(),
            LineRead::Line
        ));
        assert_eq!(buf, b"abc\n");
        buf.clear();
        assert!(matches!(
            read_line_capped(&mut r, &mut buf, 64).unwrap(),
            LineRead::Line
        ));
        assert_eq!(buf, b"def\n");
        buf.clear();
        assert!(matches!(
            read_line_capped(&mut r, &mut buf, 64).unwrap(),
            LineRead::Line
        ));
        assert_eq!(buf, b"last");
        buf.clear();
        assert!(matches!(
            read_line_capped(&mut r, &mut buf, 64).unwrap(),
            LineRead::Eof
        ));
    }

    #[test]
    fn line_reader_caps_memory() {
        let data = vec![b'a'; 10_000];
        let mut r = BufReader::with_capacity(16, Cursor::new(data));
        let mut buf = Vec::new();
        assert!(matches!(
            read_line_capped(&mut r, &mut buf, 100).unwrap(),
            LineRead::TooLong
        ));
        assert!(buf.len() <= 100);
    }

    #[test]
    fn line_trimming_handles_crlf() {
        assert_eq!(b"  {\"a\":1}\r\n".trim_ascii(), b"{\"a\":1}");
        assert!(serde_json::from_slice::<Value>(b"not json").is_err());
    }

    #[test]
    fn rejects_relative_paths() {
        assert!(fetch(Path::new("codex.exe"), Path::new("home")).is_none());
    }
}
