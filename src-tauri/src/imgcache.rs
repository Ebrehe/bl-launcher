//! Disk cache for game images (weapons, maps, ranks, dog tags, avatars…).
//!
//! The UI loads remote images through `http://blimg.localhost/?u=<url>`. The first
//! request downloads the image and stores it in the app cache folder; later requests
//! (also after a restart) are served from disk, so lists scroll without waiting on the CDN.
//! Only Battlelog's own image hosts are allowed.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use tauri::http::{Request, Response, StatusCode};
use tauri::{AppHandle, Manager, Url, UriSchemeResponder};

use crate::Http;

pub const SCHEME: &str = "blimg";

/// Hosts that may be cached, and how long an entry stays valid (None = forever).
/// Battlelog's CDN paths contain a build version or a content hash, so they never change;
/// avatars can change, so they are refreshed daily.
const HOSTS: &[(&str, Option<u64>)] = &[
    ("cdn.battlelog.com", None),
    ("d34ymitoc1pg7m.cloudfront.net", None),
    ("secure.gravatar.com", Some(24 * 3600)),
];

fn respond(responder: UriSchemeResponder, status: StatusCode, mime: &str, body: Vec<u8>) {
    let res = Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "max-age=31536000")
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()));
    responder.respond(res);
}

fn mime_for(path: &str) -> &'static str {
    let p = path.to_ascii_lowercase();
    if p.ends_with(".jpg") || p.ends_with(".jpeg") {
        "image/jpeg"
    } else if p.ends_with(".gif") {
        "image/gif"
    } else if p.ends_with(".svg") {
        "image/svg+xml"
    } else if p.ends_with(".webp") {
        "image/webp"
    } else {
        "image/png"
    }
}

fn cache_dir(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_cache_dir().ok()?.join("images");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn cache_file(dir: &PathBuf, url: &str) -> PathBuf {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    // Hash plus length keeps collisions practically impossible for this use.
    dir.join(format!("{:016x}-{}", h.finish(), url.len()))
}

fn fresh(path: &PathBuf, max_age: Option<u64>) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    match max_age {
        None => true,
        Some(secs) => meta
            .modified()
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_some_and(|age| age < Duration::from_secs(secs)),
    }
}

/// Handler for `blimg://` requests.
pub fn handle(app: &AppHandle, request: Request<Vec<u8>>, responder: UriSchemeResponder) {
    let target = Url::parse(&request.uri().to_string())
        .ok()
        .and_then(|u| u.query_pairs().find(|(k, _)| k == "u").map(|(_, v)| v.into_owned()))
        .and_then(|u| Url::parse(&u).ok());
    let Some(target) = target else {
        return respond(responder, StatusCode::BAD_REQUEST, "text/plain", b"bad url".to_vec());
    };
    let host = target.host_str().unwrap_or("").to_string();
    let Some(&(_, max_age)) = HOSTS.iter().find(|(h, _)| *h == host) else {
        return respond(responder, StatusCode::FORBIDDEN, "text/plain", b"host not allowed".to_vec());
    };
    if target.scheme() != "https" {
        return respond(responder, StatusCode::FORBIDDEN, "text/plain", b"https only".to_vec());
    }

    let url = target.to_string();
    let mime = mime_for(target.path());
    let dir = cache_dir(app);
    let file = dir.as_ref().map(|d| cache_file(d, &url));
    if let Some(f) = &file {
        if fresh(f, max_age) {
            if let Ok(bytes) = std::fs::read(f) {
                return respond(responder, StatusCode::OK, mime, bytes);
            }
        }
    }

    let http = app.state::<Http>().0.clone();
    tauri::async_runtime::spawn(async move {
        let result = async {
            let res = http.get(&url).send().await.ok()?;
            if !res.status().is_success() {
                return None;
            }
            res.bytes().await.ok().map(|b| b.to_vec())
        }
        .await;
        match result {
            Some(bytes) => {
                if let Some(f) = &file {
                    // Write to a temp name first so a half-written file is never served.
                    let tmp = f.with_extension("part");
                    if std::fs::write(&tmp, &bytes).is_ok() {
                        let _ = std::fs::rename(&tmp, f);
                    }
                }
                respond(responder, StatusCode::OK, mime, bytes);
            }
            // A missing image must fail so the UI falls back to the next candidate.
            None => respond(responder, StatusCode::NOT_FOUND, "text/plain", b"not found".to_vec()),
        }
    });
}

/// Size of the image cache in bytes and number of files.
#[tauri::command]
pub fn image_cache_info(app: AppHandle) -> (u64, u64) {
    let Some(dir) = cache_dir(&app) else { return (0, 0) };
    let mut size = 0;
    let mut count = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if let Ok(m) = e.metadata() {
                size += m.len();
                count += 1;
            }
        }
    }
    (size, count)
}

/// Deletes the image cache.
#[tauri::command]
pub fn clear_image_cache(app: AppHandle) -> Result<(), String> {
    if let Some(dir) = cache_dir(&app) {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}
