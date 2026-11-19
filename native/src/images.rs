//! Images from Battlelog's CDN, cached on disk (they never change) and shown through egui's
//! file loader. Downloads run on a few worker threads; the UI repaints when one finishes.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

pub struct Images {
    dir: PathBuf,
    ready: Arc<Mutex<HashMap<String, Option<String>>>>,
    queued: Mutex<HashSet<String>>,
    tx: Sender<(String, PathBuf)>,
}

impl Images {
    pub fn new(ctx: egui::Context) -> Self {
        let dir = crate::session::data_dir().join("images");
        let _ = std::fs::create_dir_all(&dir);
        let ready: Arc<Mutex<HashMap<String, Option<String>>>> = Arc::default();
        let (tx, rx) = channel::<(String, PathBuf)>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..4 {
            let (rx, ready, ctx) = (rx.clone(), ready.clone(), ctx.clone());
            std::thread::spawn(move || {
                let http = crate::session::http();
                loop {
                    let Ok((url, path)) = rx.lock().unwrap().recv() else {
                        break;
                    };
                    let ok = http
                        .get(&url)
                        .send()
                        .ok()
                        .filter(|r| r.status().is_success())
                        .and_then(|r| r.bytes().ok())
                        .filter(|b| !b.is_empty() && b.len() < 4_000_000)
                        .and_then(|b| std::fs::write(&path, &b).ok())
                        .is_some();
                    ready
                        .lock()
                        .unwrap()
                        .insert(url, ok.then(|| file_uri(&path)));
                    ctx.request_repaint();
                }
            });
        }
        Images {
            dir,
            ready,
            queued: Mutex::default(),
            tx,
        }
    }

    /// `file://` URI of a cached image, or None while it is being fetched (or failed).
    pub fn get(&self, url: &str) -> Option<String> {
        if url.is_empty() || !url.starts_with("https://") {
            return None;
        }
        if let Some(v) = self.ready.lock().unwrap().get(url) {
            return v.clone();
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        url.hash(&mut h);
        let ext = url
            .split('?')
            .next()
            .unwrap_or(url)
            .rsplit('.')
            .next()
            .filter(|e| e.len() <= 4)
            .unwrap_or("img");
        let path = self.dir.join(format!("{:016x}.{ext}", h.finish()));
        if path.is_file() {
            let uri = file_uri(&path);
            self.ready
                .lock()
                .unwrap()
                .insert(url.to_string(), Some(uri.clone()));
            return Some(uri);
        }
        if self.queued.lock().unwrap().insert(url.to_string()) {
            let _ = self.tx.send((url.to_string(), path));
        }
        None
    }
}

fn file_uri(p: &std::path::Path) -> String {
    // Three slashes: egui's file loader drops "file://", and "//C:/…" would be a network path.
    format!("file:///{}", p.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn egui_loads_cached_file() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let path = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap())
            .join("com.bl.launcher.native/images/04d9e8163bc26c84.jpg");
        let uri = super::file_uri(&path);
        let mut last = String::new();
        for _ in 0..50 {
            match ctx.try_load_image(&uri, egui::SizeHint::default()) {
                Ok(egui::load::ImagePoll::Ready { image }) => {
                    println!("ready {:?}", image.size);
                    return;
                }
                Ok(egui::load::ImagePoll::Pending { .. }) => {
                    last = "pending".into();
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    panic!("{uri}: {e}");
                }
            }
        }
        panic!("{uri}: {last}");
    }
}
