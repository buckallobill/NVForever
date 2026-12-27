//! Background picture loader and LRU texture cache for Code Mods (#8189) [design].

use super::*;
use crate::theme_picture::{self, Decoded};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Condvar, Mutex};
use std::thread::JoinHandle;

const WORKERS: usize = 2;
const MAX_TEXTURES: usize = 64;

struct Request {
    key: (String, String),
    repo: Repo,
    info: PictureInfo,
    is_offline: bool,
    home: EngineHome,
    max_side: u32,
    frame_gen: u64,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Request>,
    stopped: bool,
}

enum PicOutcome {
    Decoded(Decoded),
    Failed,
    OfflineMiss,
}

struct PicDone {
    key: (String, String),
    sha256: String,
    outcome: PicOutcome,
}

struct TextureEntry {
    handle: egui::TextureHandle,
    last_used_frame: u64,
    lru_seq: u64,
}

/// Manages lazy background fetching/decoding and an LRU cap of decoded `TextureHandle`s
/// keyed by picture SHA-256. Thread-free until the first picture is actually requested [design].
#[derive(Default)]
pub(super) struct PictureCache {
    textures: HashMap<String, TextureEntry>,
    failed: HashSet<(String, String)>,
    requested: HashSet<(String, String)>,
    frame_gen: u64,
    lru_seq: u64,
    shared: Option<Arc<(Mutex<Queue>, Condvar)>>,
    done_rx: Option<Receiver<PicDone>>,
    workers: Vec<JoinHandle<()>>,
    swept_tmps: bool,
}

impl Drop for PictureCache {
    fn drop(&mut self) {
        if let Some(shared) = &self.shared {
            let (lock, cvar) = &**shared;
            if let Ok(mut queue) = lock.lock() {
                queue.stopped = true;
                queue.pending.clear();
            }
            cvar.notify_all();
        }
        // Detach, do not join: a worker partway through a fetch cannot be interrupted
        // (the fetch has no cancellation), and joining would hold launcher teardown up
        // for the rest of that fetch -- up to three redirect hops at the agent's 10 s
        // timeout each. A detached worker sees `stopped` before it decodes or writes
        // anything (see `process_request`), and its send fails once this cache's
        // receiver is gone, so it exits on its own (peer review on #8769).
        self.workers.clear();
    }
}

impl PictureCache {
    pub(super) fn begin_frame(&mut self) {
        self.frame_gen += 1;
    }

    /// Prunes queued-but-unstarted requests that were not requested on the current frame so
    /// scrolling across large catalogs does not stall behind off-screen cards.
    pub(super) fn end_frame(&mut self) {
        let Some(shared) = &self.shared else {
            return;
        };
        let (lock, _) = &**shared;
        if let Ok(mut queue) = lock.lock() {
            let gen = self.frame_gen;
            queue.pending.retain(|req| {
                let keep = req.frame_gen >= gen;
                if !keep {
                    self.requested.remove(&req.key);
                }
                keep
            });
        }
    }

    pub(super) fn active_requests(&self) -> usize {
        self.requested.len()
    }

    pub(super) fn clear_failed(&mut self) {
        self.failed.clear();
    }

    pub(super) fn clear_failed_for(&mut self, repo: &Repo) {
        let lower = repo.0.to_ascii_lowercase();
        self.failed.retain(|(r, _)| *r != lower);
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.done_rx else {
            return;
        };
        let mut received = Vec::new();
        while let Ok(done) = rx.try_recv() {
            received.push(done);
        }
        for done in received {
            self.requested.remove(&done.key);
            match done.outcome {
                PicOutcome::Decoded(d) => {
                    self.lru_seq += 1;
                    let image = egui::ColorImage::from_rgba_premultiplied(
                        [d.width as usize, d.height as usize],
                        &d.rgba,
                    );
                    let handle = ctx.load_texture(
                        format!("codemod-pic-{}", done.sha256),
                        image,
                        crate::app::pictures::texture_options(),
                    );
                    self.textures.insert(
                        done.sha256,
                        TextureEntry {
                            handle,
                            last_used_frame: self.frame_gen,
                            lru_seq: self.lru_seq,
                        },
                    );
                    self.evict_lru();
                }
                PicOutcome::Failed | PicOutcome::OfflineMiss => {
                    self.failed.insert(done.key);
                }
            }
        }
    }

    fn evict_lru(&mut self) {
        while self.textures.len() > MAX_TEXTURES {
            let victim = self
                .textures
                .iter()
                .filter(|(_, entry)| entry.last_used_frame < self.frame_gen)
                .min_by_key(|(_, entry)| entry.lru_seq)
                .map(|(sha, _)| sha.clone());
            match victim {
                Some(sha) => {
                    self.textures.remove(&sha);
                }
                None => break,
            }
        }
    }

    fn ensure_workers(&mut self, home: &EngineHome, ctx: &egui::Context) {
        if self.shared.is_some() {
            return;
        }
        if !self.swept_tmps {
            install::sweep_stale_picture_tmps(home);
            self.swept_tmps = true;
        }
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, rx) = mpsc::channel();
        for _ in 0..WORKERS {
            let shared = Arc::clone(&shared);
            let tx = tx.clone();
            let ctx = ctx.clone();
            self.workers.push(std::thread::spawn(move || {
                worker_loop(shared, tx, ctx);
            }));
        }
        self.shared = Some(shared);
        self.done_rx = Some(rx);
    }

    /// Returns a ready texture handle if already decoded in memory (sharing across sources by
    /// `sha256`), or queues a background load when not already failed or in flight [design].
    pub(super) fn get_or_request(
        &mut self,
        ctx: &egui::Context,
        home: &EngineHome,
        repo: &Repo,
        info: &PictureInfo,
        is_offline: bool,
    ) -> Option<egui::TextureHandle> {
        if let Some(entry) = self.textures.get_mut(&info.sha256) {
            self.lru_seq += 1;
            entry.last_used_frame = self.frame_gen;
            entry.lru_seq = self.lru_seq;
            return Some(entry.handle.clone());
        }
        let key = (repo.0.to_ascii_lowercase(), info.sha256.clone());
        if self.failed.contains(&key) {
            return None;
        }
        if self.requested.contains(&key) {
            if let Some(shared) = &self.shared {
                let (lock, _) = &**shared;
                if let Ok(mut queue) = lock.lock() {
                    if let Some(req) = queue.pending.iter_mut().find(|r| r.key == key) {
                        req.frame_gen = self.frame_gen;
                        req.is_offline = is_offline;
                    }
                }
            }
            return None;
        }
        self.ensure_workers(home, ctx);
        let max_side = ctx
            .input(|i| i.max_texture_side)
            .min(theme_picture::MOD_TARGET as usize)
            .max(1) as u32;
        if let Some(shared) = &self.shared {
            let (lock, cvar) = &**shared;
            if let Ok(mut queue) = lock.lock() {
                if !queue.stopped {
                    queue.pending.push_back(Request {
                        key: key.clone(),
                        repo: repo.clone(),
                        info: info.clone(),
                        is_offline,
                        home: home.clone(),
                        max_side,
                        frame_gen: self.frame_gen,
                    });
                    self.requested.insert(key);
                    cvar.notify_one();
                }
            }
        }
        None
    }

    #[cfg(test)]
    pub(super) fn is_failed(&self, repo: &Repo, sha256: &str) -> bool {
        self.failed
            .contains(&(repo.0.to_ascii_lowercase(), sha256.to_owned()))
    }
}

fn worker_loop(
    shared: Arc<(Mutex<Queue>, Condvar)>,
    tx: mpsc::Sender<PicDone>,
    ctx: egui::Context,
) {
    let (lock, cvar) = &*shared;
    loop {
        let req = {
            let Ok(mut queue) = lock.lock() else {
                return;
            };
            loop {
                if queue.stopped {
                    return;
                }
                if let Some(req) = queue.pending.pop_front() {
                    break req;
                }
                let Ok(guard) = cvar.wait(queue) else {
                    return;
                };
                queue = guard;
            }
        };
        let outcome = process_request(&req, &shared);
        let done = PicDone {
            key: req.key,
            sha256: req.info.sha256,
            outcome,
        };
        if tx.send(done).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn stopped(shared: &Arc<(Mutex<Queue>, Condvar)>) -> bool {
    shared.0.lock().is_ok_and(|queue| queue.stopped)
}

fn process_request(req: &Request, shared: &Arc<(Mutex<Queue>, Condvar)>) -> PicOutcome {
    if stopped(shared) {
        return PicOutcome::Failed;
    }
    if let Some(bytes) =
        install::read_cached_picture(&req.home, &req.info.sha256, req.info.size_bytes)
    {
        return match theme_picture::decode_mod_picture(&bytes, req.max_side) {
            Ok(decoded) => PicOutcome::Decoded(decoded),
            Err(_) => PicOutcome::Failed,
        };
    }
    if req.is_offline {
        return PicOutcome::OfflineMiss;
    }
    let Ok(bytes) = fetch_picture(&req.repo, &req.info) else {
        return PicOutcome::Failed;
    };
    if stopped(shared) {
        return PicOutcome::Failed;
    }
    match theme_picture::decode_mod_picture(&bytes, req.max_side) {
        Ok(decoded) => {
            if !stopped(shared) {
                install::write_cached_picture(&req.home, &req.info.sha256, &bytes);
            }
            PicOutcome::Decoded(decoded)
        }
        Err(_) => PicOutcome::Failed,
    }
}
