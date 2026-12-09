use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, anyhow};
use mediacore_proto::mediacore;
use mediacore_transport::str0m::media::MediaData;
use tokio::sync::mpsc;
use uuid::Uuid;

const MAX_QUEUED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ACTIVE_JOBS: usize = 4;
const MAX_RETAINED_JOBS: usize = 1_000;

/// One depayloaded, encoded media frame offered to an Egress worker.
///
/// The `MediaData` retains its negotiated codec parameters and media clock.
/// Decoding, composition, and encoding happen after this bounded handoff.
#[derive(Debug)]
pub struct CapturedFrame {
    pub participant_sid: String,
    pub track_sid: String,
    pub mid: String,
    pub media: Box<MediaData>,
}

/// A bounded queue whose producer never waits for the consumer.
pub struct FrameTap<T> {
    tx: mpsc::Sender<T>,
    frames: AtomicU64,
    bytes: AtomicU64,
    dropped: Arc<AtomicU64>,
    queued_bytes: Arc<AtomicU64>,
    active: AtomicBool,
}

pub struct CaptureStats {
    pub dropped_frames: Arc<AtomicU64>,
    pub queued_bytes: Arc<AtomicU64>,
}

impl<T> FrameTap<T> {
    pub fn new(capacity: usize) -> anyhow::Result<(Arc<Self>, mpsc::Receiver<T>)> {
        anyhow::ensure!(capacity > 0, "Egress frame queue capacity must be positive");
        let (tx, rx) = mpsc::channel(capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        let queued_bytes = Arc::new(AtomicU64::new(0));
        Ok((
            Arc::new(Self {
                tx,
                frames: AtomicU64::new(0),
                bytes: AtomicU64::new(0),
                dropped,
                queued_bytes,
                active: AtomicBool::new(true),
            }),
            rx,
        ))
    }

    /// Queues a frame without blocking the publisher's media-event loop.
    pub fn push(&self, frame: T, bytes: usize) -> bool {
        if !self.active.load(Ordering::Relaxed) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }

        let bytes = bytes as u64;
        if !self.reserve_bytes(bytes) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        match self.tx.try_send(frame) {
            Ok(()) => {
                self.frames.fetch_add(1, Ordering::Relaxed);
                self.bytes.fetch_add(bytes, Ordering::Relaxed);
                true
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.queued_bytes.fetch_sub(bytes, Ordering::Relaxed);
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.queued_bytes.fetch_sub(bytes, Ordering::Relaxed);
                self.dropped.fetch_add(1, Ordering::Relaxed);
                self.active.store(false, Ordering::Relaxed);
                false
            }
        }
    }

    pub fn close(&self) {
        self.active.store(false, Ordering::Relaxed);
    }

    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    fn reserve_bytes(&self, bytes: u64) -> bool {
        if bytes > MAX_QUEUED_BYTES {
            return false;
        }
        let mut queued = self.queued_bytes.load(Ordering::Relaxed);
        loop {
            let Some(next) = queued.checked_add(bytes) else {
                return false;
            };
            if next > MAX_QUEUED_BYTES {
                return false;
            }
            match self.queued_bytes.compare_exchange_weak(
                queued,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(actual) => queued = actual,
            }
        }
    }
}

struct ActiveCapture {
    id: String,
    tap: Arc<FrameTap<CapturedFrame>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Starting,
    Active,
    Ending,
    Complete,
    Failed,
}

impl JobStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Active | Self::Ending)
    }
}

#[derive(Debug, Clone)]
pub struct EgressJob {
    pub id: String,
    pub room: String,
    pub status: JobStatus,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
    pub output: Option<PathBuf>,
    pub size: u64,
    pub error: Option<String>,
    pub request: Option<mediacore::RoomCompositeEgressRequest>,
}

#[derive(Default)]
pub struct EgressManager {
    captures: RwLock<HashMap<String, ActiveCapture>>,
    jobs: RwLock<HashMap<String, EgressJob>>,
    lookup_drops: AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureSummary {
    pub id: String,
    pub frames: u64,
    pub bytes: u64,
    pub dropped: u64,
}

impl EgressManager {
    /// Begins capture for a room and returns the worker's bounded frame queue.
    ///
    /// This is capture plumbing only; callers must not report a recording as
    /// active until a media worker has accepted the job.
    pub fn start_capture(
        &self,
        room: &str,
        capacity: usize,
    ) -> anyhow::Result<(String, mpsc::Receiver<CapturedFrame>)> {
        let (id, receiver, _) = self.start_job(room, capacity, None, None)?;
        Ok((id, receiver))
    }

    pub fn start_job(
        &self,
        room: &str,
        capacity: usize,
        output: Option<PathBuf>,
        request: Option<mediacore::RoomCompositeEgressRequest>,
    ) -> anyhow::Result<(String, mpsc::Receiver<CapturedFrame>, CaptureStats)> {
        anyhow::ensure!(!room.trim().is_empty(), "room name must not be empty");
        let (tap, receiver) = FrameTap::new(capacity)?;
        let mut captures = self
            .captures
            .write()
            .map_err(|_| anyhow!("Egress capture registry is poisoned"))?;
        anyhow::ensure!(
            !captures.contains_key(room),
            "an Egress capture is already active for room `{room}`"
        );

        let id = Uuid::new_v4().to_string();
        let mut jobs = self
            .jobs
            .write()
            .map_err(|_| anyhow!("Egress job registry is poisoned"))?;
        anyhow::ensure!(
            jobs.values().filter(|job| job.status.is_active()).count() < MAX_ACTIVE_JOBS,
            "MediaCore already has {MAX_ACTIVE_JOBS} active Egress jobs"
        );
        if jobs.len() >= MAX_RETAINED_JOBS {
            let oldest_terminal = jobs
                .values()
                .filter(|job| !job.status.is_active())
                .min_by_key(|job| job.started_at_ms)
                .map(|job| job.id.clone());
            let Some(oldest_terminal) = oldest_terminal else {
                anyhow::bail!("Egress job history is full");
            };
            jobs.remove(&oldest_terminal);
        }
        jobs.insert(
            id.clone(),
            EgressJob {
                id: id.clone(),
                room: room.to_owned(),
                status: JobStatus::Starting,
                started_at_ms: now_ms(),
                ended_at_ms: 0,
                output,
                size: 0,
                error: None,
                request,
            },
        );
        captures.insert(
            room.to_owned(),
            ActiveCapture {
                id: id.clone(),
                tap,
            },
        );
        let tap = &captures.get(room).expect("capture inserted above").tap;
        Ok((
            id,
            receiver,
            CaptureStats {
                dropped_frames: Arc::clone(&tap.dropped),
                queued_bytes: Arc::clone(&tap.queued_bytes),
            },
        ))
    }

    pub fn mark_active(&self, id: &str) -> anyhow::Result<()> {
        self.update_job(id, |job| {
            if job.status == JobStatus::Starting {
                job.status = JobStatus::Active;
            }
        })
    }

    pub fn mark_complete(&self, id: &str, output: PathBuf, size: u64) -> anyhow::Result<()> {
        self.update_job(id, |job| {
            job.status = JobStatus::Complete;
            job.ended_at_ms = now_ms();
            job.output = Some(output);
            job.size = size;
        })
    }

    pub fn mark_failed(&self, id: &str, error: String) -> anyhow::Result<()> {
        let mut captures = self
            .captures
            .write()
            .map_err(|_| anyhow!("Egress capture registry is poisoned"))?;
        if let Some(room) = captures
            .iter()
            .find_map(|(room, capture)| (capture.id == id).then(|| room.clone()))
        {
            if let Some(capture) = captures.remove(&room) {
                capture.tap.close();
            }
        }
        drop(captures);
        self.update_job(id, |job| {
            job.status = JobStatus::Failed;
            job.ended_at_ms = now_ms();
            job.error = Some(error);
        })
    }

    fn update_job(&self, id: &str, update: impl FnOnce(&mut EgressJob)) -> anyhow::Result<()> {
        let mut jobs = self
            .jobs
            .write()
            .map_err(|_| anyhow!("Egress job registry is poisoned"))?;
        let job = jobs
            .get_mut(id)
            .ok_or_else(|| anyhow!("Egress job `{id}` was not found"))?;
        update(job);
        Ok(())
    }

    pub fn job(&self, id: &str) -> anyhow::Result<EgressJob> {
        self.jobs
            .read()
            .map_err(|_| anyhow!("Egress job registry is poisoned"))?
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("Egress job `{id}` was not found"))
    }

    pub fn list_jobs(
        &self,
        room: Option<&str>,
        active_only: bool,
    ) -> anyhow::Result<Vec<EgressJob>> {
        let jobs = self
            .jobs
            .read()
            .map_err(|_| anyhow!("Egress job registry is poisoned"))?;
        let mut items = jobs
            .values()
            .filter(|job| room.is_none_or(|room| job.room == room))
            .filter(|job| !active_only || job.status.is_active())
            .cloned()
            .collect::<Vec<_>>();
        items.sort_by_key(|job| job.started_at_ms);
        Ok(items)
    }

    /// Offers a frame to the room's active capture, if any.
    ///
    /// Lock contention is counted and drops this frame rather than stalling a
    /// publisher's event loop. There is no per-frame allocation when the room
    /// has no active Egress capture.
    pub fn capture(
        &self,
        room: &str,
        participant_sid: &str,
        track_sid: &str,
        media: Box<MediaData>,
    ) {
        let tap = match self.captures.try_read() {
            Ok(captures) => captures.get(room).map(|capture| Arc::clone(&capture.tap)),
            Err(_) => {
                self.lookup_drops.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let Some(tap) = tap else {
            return;
        };

        let bytes = media.data.len();
        let frame = CapturedFrame {
            participant_sid: participant_sid.to_owned(),
            track_sid: track_sid.to_owned(),
            mid: media.mid.to_string(),
            media,
        };
        tap.push(frame, bytes);
    }

    /// Stops capture and reports only what the tap observed.
    ///
    /// The caller still has to drain/finalize its worker and validate the
    /// output before it may report Egress completion.
    pub fn stop_capture(&self, id: &str) -> anyhow::Result<CaptureSummary> {
        let mut captures = self
            .captures
            .write()
            .map_err(|_| anyhow!("Egress capture registry is poisoned"))?;
        let room = captures
            .iter()
            .find_map(|(room, capture)| (capture.id == id).then(|| room.clone()))
            .ok_or_else(|| anyhow!("Egress capture `{id}` was not found"))?;
        let capture = captures
            .remove(&room)
            .context("Egress capture disappeared while stopping")?;
        capture.tap.close();
        drop(captures);
        self.update_job(id, |job| {
            if job.status.is_active() {
                job.status = JobStatus::Ending;
            }
        })?;

        Ok(CaptureSummary {
            id: capture.id,
            frames: capture.tap.frames(),
            bytes: capture.tap.bytes(),
            dropped: capture.tap.dropped(),
        })
    }

    pub fn lookup_drops(&self) -> u64 {
        self.lookup_drops.load(Ordering::Relaxed)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_tap_drops_when_full_and_stops_cleanly() {
        let (tap, mut receiver) = FrameTap::new(1).unwrap();

        assert!(tap.push(1, 10));
        assert!(!tap.push(2, 20));
        assert_eq!(tap.frames(), 1);
        assert_eq!(tap.bytes(), 10);
        assert_eq!(tap.dropped(), 1);

        tap.close();
        assert!(!tap.push(3, 30));
        assert_eq!(receiver.recv().await, Some(1));
        assert_eq!(tap.frames(), 1);
    }

    #[test]
    fn bounded_tap_rejects_frames_that_exceed_the_byte_budget() {
        let (tap, _receiver) = FrameTap::new(2).unwrap();

        assert!(tap.push(1, MAX_QUEUED_BYTES as usize));
        assert!(!tap.push(2, 1));
        assert_eq!(tap.dropped(), 1);
    }

    #[tokio::test]
    async fn capture_lifecycle_is_room_scoped_and_closes_receiver_on_stop() {
        let manager = EgressManager::default();
        let (id, mut receiver) = manager.start_capture("room-a", 2).unwrap();

        assert!(manager.start_capture("room-a", 2).is_err());
        assert!(manager.start_capture("room-b", 2).is_ok());

        let summary = manager.stop_capture(&id).unwrap();
        assert_eq!(summary.id, id);
        assert_eq!(summary.frames, 0);
        assert!(receiver.recv().await.is_none());
        assert!(manager.stop_capture(&summary.id).is_err());
        assert_eq!(manager.job(&id).unwrap().status, JobStatus::Ending);
    }

    #[tokio::test]
    async fn failed_job_closes_capture_and_keeps_failure_visible() {
        let manager = EgressManager::default();
        let (id, mut receiver, _) = manager.start_job("room-a", 2, None, None).unwrap();

        manager
            .mark_failed(&id, "FFmpeg is unavailable".to_owned())
            .unwrap();

        assert!(receiver.recv().await.is_none());
        let job = manager.job(&id).unwrap();
        assert_eq!(job.status, JobStatus::Failed);
        assert_eq!(job.error.as_deref(), Some("FFmpeg is unavailable"));
    }

    #[test]
    fn completed_job_is_terminal_and_retains_output_metadata() {
        let manager = EgressManager::default();
        let (id, _receiver, _) = manager.start_job("room-a", 2, None, None).unwrap();

        manager.mark_active(&id).unwrap();
        manager.stop_capture(&id).unwrap();
        manager
            .mark_complete(&id, PathBuf::from("room-a.mp4"), 1024)
            .unwrap();

        let job = manager.job(&id).unwrap();
        assert_eq!(job.status, JobStatus::Complete);
        assert_eq!(job.output, Some(PathBuf::from("room-a.mp4")));
        assert_eq!(job.size, 1024);
        assert!(manager.list_jobs(Some("room-a"), true).unwrap().is_empty());
    }

    #[test]
    fn limits_active_jobs_across_rooms() {
        let manager = EgressManager::default();
        let mut receivers = Vec::new();
        for index in 0..MAX_ACTIVE_JOBS {
            let (_, receiver, _) = manager
                .start_job(&format!("room-{index}"), 1, None, None)
                .unwrap();
            receivers.push(receiver);
        }

        assert!(manager.start_job("room-over-limit", 1, None, None).is_err());
    }
}
