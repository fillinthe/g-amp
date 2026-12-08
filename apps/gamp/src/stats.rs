//! Usage and problem reports, the same as the other G Workshop apps (GCarve,
//! GBurn, GSketch) and to the same server: a count each time Gamp opens
//! (with its version, system and language) and a short report when
//! something goes wrong (only wording Gamp itself holds, never what filled
//! it in, plus Gamp's version and the system). The server keeps day counts
//! and problem reports (30 days), nothing that says who sent them: no
//! account, no id, no IP address. Gamp says so on the first start;
//! Options turns it off, and Delete my data… erases what Gamp keeps.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// G Workshop's server, as the other apps use.
const BASE: &str = "https://gcarve.app";
/// Where Gamp 0.3.30 kept per-install stats; still erases them on request.
const OLD: &str = "https://gampapp.com/api/stats/delete";

fn post(url: &str, body: serde_json::Value) -> bool {
    // Tests stay offline, except the end-to-end run against the live server.
    if cfg!(test) && std::env::var_os("GAMP_E2E").is_none() {
        return false;
    }
    let client = reqwest::blocking::Client::builder().user_agent(concat!("Gamp/", env!("CARGO_PKG_VERSION"))).timeout(Duration::from_secs(8)).build();
    client.ok().and_then(|c| c.post(url).header("Content-Type", "application/json").body(body.to_string()).send().ok()).is_some_and(|r| r.status().is_success())
}

fn background(url: String, body: serde_json::Value) {
    let _ = std::thread::Builder::new().name("gamp-reports".into()).spawn(move || post(&url, body));
}

fn system() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Gamp opened: one count for the day (detail: version, system, language).
pub fn opened(lang: &str) {
    let detail = format!("{} {} {lang}", env!("CARGO_PKG_VERSION"), system());
    background(format!("{BASE}/api/event"), serde_json::json!({ "name": "gamp-open", "detail": detail }));
}

/// Something went wrong: reported only as wording Gamp itself holds (see
/// `safe`), and each wording once per run, so a list of failing tracks is
/// one report.
pub fn problem(message: &str, why: Option<String>) {
    static SENT: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let Some(mut message) = safe(message) else { return };
    if let Some(why) = why {
        message = format!("{message} [{why}]");
    }
    if !SENT.lock().unwrap().get_or_insert_with(HashSet::new).insert(message.clone()) {
        return;
    }
    let body = serde_json::json!({
        "source": "app",
        "message": format!("Gamp: {message}"),
        "where": format!("Gamp v{} {}", env!("CARGO_PKG_VERSION"), system()),
    });
    background(format!("{BASE}/api/error"), body);
}

/// Erases what Gamp 0.3.30 sent under this install's id (waits a few
/// seconds at most). Once it's gone, `old_gone` says so and the id is
/// dropped from the session; until then every start tries again.
pub fn forget_old(id: &str) {
    if !id.is_empty() && post(OLD, serde_json::json!({ "id": id })) {
        OLD_GONE.store(true, Ordering::Relaxed);
    }
}

static OLD_GONE: AtomicBool = AtomicBool::new(false);

pub fn old_gone() -> bool {
    OLD_GONE.load(Ordering::Relaxed)
}

/// What may leave the computer: nothing that came from outside Gamp's own
/// code. A message is sent only when it is one of Gamp's fixed wordings
/// (the keys of the translation tables, with `{}` still unfilled), and a
/// crash only as the place in Gamp's source. Anything else (a server's
/// reply, a file name, a title) is not sent at all.
pub fn safe(message: &str) -> Option<String> {
    if message.contains("CRASHED") || message.contains("panicked") {
        let place = message.split_whitespace().map(|w| w.trim_end_matches(':').replace('\\', "/")).find(|w| {
            (w.starts_with("apps/") || w.starts_with("crates/"))
                && w.contains(".rs:")
                && w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | ':'))
        });
        return Some(format!("Crashed at {}", place.as_deref().unwrap_or("an unknown place")));
    }
    gamp_ui::lang::table(1).contains_key(message).then(|| message.to_string())
}

/// File types a report may name: fixed words, so nothing from the file
/// itself (its name, its folder) can go with it.
const KINDS: &[&str] = &[
    "mp3", "mp2", "flac", "m4a", "m4b", "mp4", "aac", "ogg", "oga", "opus", "wav", "aif", "aiff", "alac", "mka", "webm", "caf", "wv", "wma", "asf", "ape", "mpc",
    "ac3", "dts", "dsf", "dff", "mid", "midi", "amr", "tta", "spx", "ra", "mod", "xm", "it", "s3m",
];

/// Why something failed, as Gamp's own fixed words, picked from the error
/// the person saw (which itself is never sent), plus the file's type when
/// it's a known one: "unsupported format: wma".
pub fn why(error: &str, kind: Option<&str>) -> String {
    let reason = reason(error);
    match kind.and_then(|k| KINDS.iter().find(|w| **w == k)) {
        Some(k) => format!("{reason}: {k}"),
        None => reason.to_string(),
    }
}

fn reason(error: &str) -> &'static str {
    let e = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["no such file", "os error 2)", "not found", "404"]) {
        "not found"
    } else if has(&["permission", "os error 13", "401", "403", "denied"]) {
        "no access"
    } else if has(&["unsupported", "no audio in", "codec", "can't seek"]) {
        "unsupported format"
    } else if has(&["malformed", "decode", "invalid", "end of stream", "unexpected eof"]) {
        "damaged file"
    } else if has(&["timed out", "timeout", "connect", "dns", "request", "network", "reset", "http"]) {
        "network"
    } else if has(&["output device"]) {
        "no sound output"
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::{safe, why};

    #[test]
    fn reasons_are_gamps_own_words() {
        assert_eq!(why("io error: No such file or directory (os error 2)", None), "not found");
        assert_eq!(why("Permission denied (os error 13)", Some("mp3")), "no access: mp3");
        assert_eq!(why("unsupported feature: core (probe): no suitable format reader found", Some("wma")), "unsupported format: wma");
        assert_eq!(why("malformed stream: invalid frame", Some("flac")), "damaged file: flac");
        assert_eq!(why("error sending request: operation timed out", None), "network");
        assert_eq!(why("Wish You Were Here", Some("Wish You Were Here")), "other");
        // A type that isn't a known word (a made-up extension, part of a name) isn't sent.
        assert_eq!(why("unsupported feature", Some("ann's mix")), "unsupported format");
    }

    #[test]
    fn reports_carry_nothing_from_outside_gamp() {
        // Gamp's own wording goes, unfilled.
        assert_eq!(safe("CAN'T PLAY: {}").as_deref(), Some("CAN'T PLAY: {}"));
        // Filled in, or from a server: not sent.
        for leak in [
            "CAN'T PLAY: Wish You Were Here",
            "Can't reach Home Server: timed out",
            "No such file: /Users/ann/Music/Pink Floyd/Wish You Were Here.mp3",
            r"denied C:\Users\bob\x and me@mail.com, nas.local:5000",
            "CAN'T REACH http://192.168.1.5:32400/library (timed out)",
        ] {
            assert_eq!(safe(leak), None, "{leak}");
        }
        // A crash: only the place in Gamp's source, on any system.
        assert_eq!(safe("CAN'T GO ON (CRASHED LAST TIME): panicked at apps/gamp/src/app.rs:12:5: no file /Users/ann/Song.mp3").as_deref(), Some("Crashed at apps/gamp/src/app.rs:12:5"));
        assert_eq!(safe(r"CAN'T GO ON (CRASHED LAST TIME): panicked at apps\gamp\src\app.rs:12:5: x").as_deref(), Some("Crashed at apps/gamp/src/app.rs:12:5"));
        assert_eq!(safe("CAN'T GO ON (CRASHED LAST TIME): panicked at /Users/ann/.cargo/registry/src/x/lib.rs:1:1: ann@mail.com").as_deref(), Some("Crashed at an unknown place"));
    }
}
