//! Which picture is decoded next, and how many at once.

use crate::pictures::decode::decode_kept;
use crate::pictures::{Decoded, FRAME_MS, ms};
use gpui::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Decodes at a time: half the cores, 2 to 4. Each holds a row of the file
/// and the shrunken picture (a JPEG its IDCT output), so the transient stays
/// small while a page of cards still fills about as fast as before.
pub(crate) static DECODERS: std::sync::LazyLock<async_lock::Semaphore> = std::sync::LazyLock::new(|| {
    async_lock::Semaphore::new(std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 4))
});

/// More decoders while a masonry is on screen (`boost_decoders`): the cores but two, 10 at
/// most in all. A PNG shrinks row by row as it decodes, so each holds little.
pub(crate) static EXTRA: std::sync::LazyLock<async_lock::Semaphore> = std::sync::LazyLock::new(|| {
    let n = std::thread::available_parallelism().map_or(2, |n| n.get());
    let base = (n / 2).clamp(2, 4);
    async_lock::Semaphore::new(n.saturating_sub(2).clamp(base, 10) - base)
});

/// Until when (`ms`) the extra decoders may run.
pub(crate) static BOOST: AtomicU64 = AtomicU64::new(0);

/// Decodes waiting for a decoder, taken in the order they were asked for (the
/// order pictures paint in, top to bottom), save those a view ranked (`rank_pictures`).
pub(crate) static QUEUE: std::sync::Mutex<Vec<Job>> = std::sync::Mutex::new(Vec::new());

pub(crate) static SEQ: AtomicU64 = AtomicU64::new(0);

/// How soon each file is wanted, as the last view to rank them said: lower first, all before
/// the unranked.
pub(crate) static RANKS: std::sync::Mutex<Option<HashMap<Arc<Path>, u32>>> = std::sync::Mutex::new(None);

pub(crate) type Work = Result<(Arc<Path>, u32), std::pin::Pin<Box<dyn std::future::Future<Output = Decoded> + Send>>>;

pub(crate) struct Job {
    pub(super) seq: u64,
    pub(super) work: Work,
    pub(super) slot: std::sync::Weak<()>,
    pub(super) wanted: Arc<AtomicU64>,
    pub(super) window: WindowId,
    pub(super) out: Arc<async_lock::OnceCell<Option<Decoded>>>,
}

/// Runs the earliest waiting decode, or skips it (None) when its slot is gone
/// or the last frame of its window no longer drew it (scrolled past).
pub(crate) async fn run_next() {
    let extra = if BOOST.load(Ordering::Relaxed) > ms() { EXTRA.try_acquire() } else { None };
    let _permit = match extra {
        Some(p) => p,
        None => DECODERS.acquire().await,
    };
    let job = {
        let mut q = QUEUE.lock().unwrap();
        let ranks = RANKS.lock().unwrap();
        let rank = |j: &Job| match (&j.work, ranks.as_ref()) {
            (Ok((p, _)), Some(r)) => r.get(p).copied().unwrap_or(u32::MAX),
            _ => u32::MAX,
        };
        q.iter().enumerate().min_by_key(|(_, j)| (rank(j), j.seq)).map(|(i, _)| i).map(|i| q.swap_remove(i))
    };
    let Some(job) = job else { return };
    let frame = FRAME_MS.lock().unwrap().iter().find(|(w, _)| *w == job.window).map_or(0, |f| f.1);
    let skip = job.slot.strong_count() == 0 || job.wanted.load(Ordering::Relaxed) < frame;
    let d = if skip {
        None
    } else {
        Some(match job.work {
            Ok((p, c)) => decode_kept(&p, c),
            Err(fut) => fut.await,
        })
    };
    if d.is_some() {
        DECODED.store(true, Ordering::Relaxed);
    }
    let _ = job.out.set(d).await;
}

/// A decode finished since the last sweep (its buffers are freed by now).
pub(crate) static DECODED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The extra decoders run for the next second: a masonry asks each frame it is drawn.
pub(crate) fn boost_decoders() {
    BOOST.store(ms() + 1000, Ordering::Relaxed);
}

/// Which pictures a view wants first, lowest first (a masonry: those on screen, nearest the
/// middle, then those coming). Replaces the last ranking.
pub(crate) fn rank_pictures(ranks: HashMap<Arc<Path>, u32>) {
    *RANKS.lock().unwrap() = Some(ranks);
}
