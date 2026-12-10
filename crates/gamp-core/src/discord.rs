//! Discord Rich Presence ("Listening to Gamp") over Discord's local IPC
//! socket, no SDK. A background thread does the talking: when Discord isn't
//! running nothing happens, and it's picked up once Discord starts.

use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const CLIENT_ID: Option<&str> = option_env!("GAMP_DISCORD_ID");

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

/// Discord takes about 5 updates per 20 s.
const MIN_GAP: Duration = Duration::from_secs(4);
/// How often to look for Discord while there's something to show.
const RETRY: Duration = Duration::from_secs(15);

pub fn available() -> bool {
    CLIENT_ID.is_some_and(|id| !id.is_empty())
}

/// What should show.
#[derive(Clone, Debug, PartialEq)]
struct Now {
    title: String,
    artist: String,
    /// Unix ms when the track (would have) started, given the position.
    start_ms: i64,
    duration: Option<f64>,
    playing: bool,
}

pub struct Presence {
    tx: Option<Sender<Option<Now>>>,
}

impl Default for Presence {
    fn default() -> Self {
        Self::new()
    }
}

impl Presence {
    pub fn new() -> Presence {
        let Some(id) = CLIENT_ID.filter(|id| !id.is_empty()) else { return Presence { tx: None } };
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().name("gamp-discord".into()).spawn(move || run(id, rx)) {
            Ok(_) => Presence { tx: Some(tx) },
            Err(e) => {
                log::warn!("Discord presence is off: {e}");
                Presence { tx: None }
            }
        }
    }

    /// Cheap: call it as often as you like, the thread sends only changes.
    pub fn set(&self, title: &str, artist: &str, elapsed: f64, duration: Option<f64>, playing: bool) {
        let elapsed = if elapsed.is_finite() { elapsed.max(0.0) } else { 0.0 };
        let now = Now {
            title: title.trim().into(),
            artist: artist.trim().into(),
            start_ms: unix_ms() - (elapsed * 1000.0) as i64,
            duration: duration.filter(|d| d.is_finite() && *d > 0.0),
            playing,
        };
        self.send(Some(now));
    }

    pub fn clear(&self) {
        self.send(None);
    }

    fn send(&self, now: Option<Now>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(now);
        }
    }
}

fn unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Same as far as Discord's display goes: a start that moved under 2 s is
/// just the clock, not a seek.
fn same(a: &Option<Now>, b: &Option<Now>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.title == b.title
                && a.artist == b.artist
                && a.duration == b.duration
                && a.playing == b.playing
                && (!a.playing || (a.start_ms - b.start_ms).abs() < 2000)
        }
        _ => false,
    }
}

fn run(id: &'static str, rx: Receiver<Option<Now>>) {
    let mut conn: Option<Conn> = None;
    let mut want: Option<Now> = None;
    // What Discord shows from us (None: unknown, after a broken connection).
    let mut shown: Option<Option<Now>> = Some(None);
    let mut sent_at: Option<Instant> = None;
    let mut tried_at: Option<Instant> = None;
    let left = |t: Option<Instant>, gap: Duration| t.map_or(Duration::ZERO, |t| gap.saturating_sub(t.elapsed()));
    loop {
        let synced = shown.as_ref().is_some_and(|s| same(s, &want));
        let wait = if synced {
            Duration::from_secs(3600)
        } else {
            let reconnect = if conn.is_none() { left(tried_at, RETRY) } else { Duration::ZERO };
            left(sent_at, MIN_GAP).max(reconnect)
        };
        match rx.recv_timeout(wait) {
            Ok(w) => want = rx.try_iter().last().unwrap_or(w),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if shown.as_ref().is_some_and(|s| same(s, &want)) || !left(sent_at, MIN_GAP).is_zero() {
            continue;
        }
        if conn.is_none() {
            if want.is_none() {
                // Not connected: nothing of ours is showing.
                shown = Some(None);
                continue;
            }
            if !left(tried_at, RETRY).is_zero() {
                continue;
            }
            tried_at = Some(Instant::now());
            match Conn::open(id) {
                Ok(c) => conn = Some(c),
                Err(e) => {
                    log::debug!("Discord not reachable: {e}");
                    continue;
                }
            }
        }
        let Some(c) = conn.as_mut() else { continue };
        sent_at = Some(Instant::now());
        match c.set(want.as_ref()) {
            Ok(()) => shown = Some(want.clone()),
            Err(e) => {
                // Discord quit or restarted: connect again on the next pass.
                log::debug!("Discord connection lost: {e}");
                conn = None;
                shown = None;
                tried_at = None;
            }
        }
    }
}

/// One frame: u32 LE opcode, u32 LE length, then JSON.
fn encode(op: u32, body: &Value) -> Vec<u8> {
    let json = body.to_string();
    let mut out = Vec::with_capacity(8 + json.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(json.as_bytes());
    out
}

fn read_frame(r: &mut impl Read) -> io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    r.read_exact(&mut head)?;
    let [a, b, c, d, e, f, g, h] = head;
    let op = u32::from_le_bytes([a, b, c, d]);
    let len = u32::from_le_bytes([e, f, g, h]) as usize;
    if len > 1 << 20 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Discord frame too big"));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body)?))
}

/// Discord wants 2 to 128 characters in a text field.
fn fit(s: &str) -> String {
    let mut t: String = s.chars().take(128).collect();
    while t.chars().count() < 2 {
        // ponytail: a blank Braille cell, since Discord trims plain spaces; unverified against a live client.
        t.push('\u{2800}');
    }
    t
}

fn activity(n: &Now) -> Value {
    let mut a = json!({ "type": 2, "assets": { "large_image": "gamp", "large_text": "Gamp" } });
    if !n.title.is_empty() {
        a["details"] = json!(fit(&n.title));
    }
    if !n.artist.is_empty() {
        a["state"] = json!(fit(&n.artist));
    }
    // Paused: no timestamps, so no running clock.
    if n.playing {
        let mut ts = json!({ "start": n.start_ms });
        if let Some(d) = n.duration {
            ts["end"] = json!(n.start_ms + (d * 1000.0) as i64);
        }
        a["timestamps"] = ts;
    }
    a
}

/// SET_ACTIVITY; no activity clears it.
fn set_activity(pid: u32, now: Option<&Now>, nonce: u64) -> Value {
    let mut args = json!({ "pid": pid });
    if let Some(n) = now {
        args["activity"] = activity(n);
    }
    json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": nonce.to_string() })
}

#[cfg(unix)]
type Pipe = std::os::unix::net::UnixStream;
#[cfg(not(unix))]
type Pipe = std::fs::File;

/// Where Discord's socket may be: the runtime/temp folder, plus the
/// Flatpak and Snap builds' subfolders, numbered 0 to 9.
#[cfg(unix)]
fn socket_paths(env: impl Fn(&str) -> Option<String>) -> Vec<std::path::PathBuf> {
    let base = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().find_map(|k| env(k).filter(|v| !v.is_empty())).unwrap_or_else(|| "/tmp".into());
    let base = std::path::Path::new(&base);
    let mut out = Vec::new();
    for i in 0..10 {
        for sub in ["", "app/com.discordapp.Discord", "snap.discord"] {
            out.push(base.join(sub).join(format!("discord-ipc-{i}")));
        }
    }
    out
}

#[cfg(unix)]
fn connect() -> io::Result<Pipe> {
    let s = socket_paths(|k| std::env::var(k).ok())
        .into_iter()
        .find_map(|p| Pipe::connect(p).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Discord isn't running"))?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(s)
}

// ponytail: Windows pipe reads have no timeout; Discord answers every command, so a read only hangs if Discord does.
#[cfg(not(unix))]
fn connect() -> io::Result<Pipe> {
    (0..10)
        .find_map(|i| std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Discord isn't running"))
}

struct Conn {
    pipe: Pipe,
    nonce: u64,
}

impl Conn {
    fn open(id: &str) -> io::Result<Conn> {
        let mut c = Conn { pipe: connect()?, nonce: 0 };
        c.pipe.write_all(&encode(HANDSHAKE, &json!({ "v": 1, "client_id": id })))?;
        let (_, v) = c.read()?;
        if v["evt"] != "READY" {
            return Err(io::Error::other(format!("Discord said no: {}", v["data"]["message"])));
        }
        Ok(c)
    }

    /// The next frame, answering pings on the way.
    fn read(&mut self) -> io::Result<(u32, Value)> {
        loop {
            let (op, v) = read_frame(&mut self.pipe)?;
            match op {
                PING => self.pipe.write_all(&encode(PONG, &v))?,
                CLOSE => return Err(io::Error::new(io::ErrorKind::ConnectionAborted, format!("Discord closed: {}", v["message"]))),
                _ => return Ok((op, v)),
            }
        }
    }

    fn set(&mut self, now: Option<&Now>) -> io::Result<()> {
        self.nonce += 1;
        self.pipe.write_all(&encode(FRAME, &set_activity(std::process::id(), now, self.nonce)))?;
        let (_, v) = self.read()?;
        if v["evt"] == "ERROR" {
            // A refused activity: keep the connection, don't resend it.
            log::warn!("Discord didn't take the presence: {}", v["data"]["message"]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(playing: bool, duration: Option<f64>) -> Now {
        Now { title: "Song".into(), artist: "Band".into(), start_ms: 1_000_000, duration, playing }
    }

    #[test]
    fn frame_round_trip() {
        let msg = set_activity(42, Some(&now(true, Some(180.0))), 7);
        let bytes = encode(FRAME, &msg);
        assert_eq!(&bytes[..4], &1u32.to_le_bytes());
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize, bytes.len() - 8);
        let mut r = io::Cursor::new([bytes, encode(HANDSHAKE, &json!({ "v": 1, "client_id": "1" }))].concat());
        assert_eq!(read_frame(&mut r).unwrap(), (FRAME, msg));
        assert_eq!(read_frame(&mut r).unwrap(), (HANDSHAKE, json!({ "v": 1, "client_id": "1" })));
        assert!(read_frame(&mut r).is_err(), "nothing left");
        // A short frame is an error, not a hang or a panic.
        let mut cut = io::Cursor::new(encode(FRAME, &json!({ "a": 1 }))[..10].to_vec());
        assert!(read_frame(&mut cut).is_err());
    }

    #[test]
    fn activity_shape() {
        let m = set_activity(42, Some(&now(true, Some(180.0))), 7);
        assert_eq!(m["cmd"], "SET_ACTIVITY");
        assert_eq!(m["nonce"], "7");
        assert_eq!(m["args"]["pid"], 42);
        let a = &m["args"]["activity"];
        assert_eq!(a["type"], 2);
        assert_eq!(a["details"], "Song");
        assert_eq!(a["state"], "Band");
        assert_eq!(a["assets"]["large_image"], "gamp");
        assert_eq!(a["timestamps"], json!({ "start": 1_000_000, "end": 1_180_000 }));
        // Unknown length: start only. Paused: no clock at all.
        assert_eq!(activity(&now(true, None))["timestamps"], json!({ "start": 1_000_000 }));
        assert!(activity(&now(false, Some(180.0))).get("timestamps").is_none());
        // Clearing sends no activity.
        assert!(set_activity(42, None, 8)["args"].get("activity").is_none());
    }

    #[test]
    fn text_fits() {
        assert_eq!(fit("x").chars().count(), 2);
        assert_eq!(fit(&"y".repeat(300)).chars().count(), 128);
        assert_eq!(fit("ok"), "ok");
    }

    #[test]
    fn small_drift_is_not_a_change() {
        let a = Some(now(true, Some(180.0)));
        let mut b = now(true, Some(180.0));
        b.start_ms += 1500;
        assert!(same(&a, &Some(b.clone())));
        b.start_ms += 5000;
        assert!(!same(&a, &Some(b)), "a seek");
        let mut p = now(false, Some(180.0));
        let q = Some(p.clone());
        p.start_ms += 60_000;
        assert!(same(&q, &Some(p)), "paused: position doesn't matter");
        assert!(!same(&a, &None));
    }

    #[cfg(unix)]
    #[test]
    fn socket_places() {
        let env = |k: &str| (k == "TMPDIR").then(|| "/run/x".to_string());
        let p = socket_paths(env);
        assert_eq!(p.len(), 30);
        assert_eq!(p[0], std::path::Path::new("/run/x/discord-ipc-0"));
        assert!(p.contains(&"/run/x/app/com.discordapp.Discord/discord-ipc-3".into()));
        assert!(p.contains(&"/run/x/snap.discord/discord-ipc-9".into()));
        assert_eq!(socket_paths(|_| None)[0], std::path::Path::new("/tmp/discord-ipc-0"));
    }
}
