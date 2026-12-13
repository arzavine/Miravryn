use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::Instant;

use miravryn_protocol::{SessionPacket, VideoCodec};

/// Single encoded video packet queued for FFmpeg decoding.
#[derive(Debug, Clone)]
pub struct VideoPacket {
    pub codec: VideoCodec,
    pub pts_us: Option<i64>,
    pub is_key_frame: bool,
    pub is_config: bool,
    pub data: Vec<u8>,
    pub recv_at: Instant,
}

#[derive(Debug, Clone)]
pub enum VideoQueueItem {
    Session(SessionPacket),
    Packet(VideoPacket),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VideoQueueStats {
    pub capacity: usize,
    pub enqueued_packets: u64,
    pub dropped_gop_packets: u64,
    pub idr_flushes: u64,
    pub max_occupancy: usize,
    pub current_occupancy: usize,
}

#[derive(Debug)]
struct QueueState {
    items: VecDeque<VideoQueueItem>,
    latest_config: Option<Vec<u8>>,
    closed: bool,
    stats: VideoQueueStats,
}

/// Bounded packet queue decoupling socket demuxing from FFmpeg decoding.
///
/// Never drops individual P/B-frames mid-GOP. When saturated (`len >= capacity`), an incoming
/// keyframe flushes stale pre-IDR queued packets (preserving the latest pending `SessionPacket`
/// and prepending cached `CONFIG` extradata for H.264/H.265 if needed) to snap latency back cleanly.
#[derive(Debug)]
pub struct VideoPacketQueue {
    inner: Mutex<QueueState>,
    not_empty: Condvar,
    not_full: Condvar,
}

impl VideoPacketQueue {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            inner: Mutex::new(QueueState {
                items: VecDeque::with_capacity(cap),
                latest_config: None,
                closed: false,
                stats: VideoQueueStats {
                    capacity: cap,
                    ..VideoQueueStats::default()
                },
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
        }
    }

    pub fn update_latest_config(&self, config: &[u8]) {
        let mut guard = self.inner.lock().expect("video queue mutex poisoned");
        guard.latest_config = Some(config.to_vec());
    }

    /// Enqueues an item. Returns `false` if the queue has been closed for shutdown.
    pub fn push(&self, mut item: VideoQueueItem) -> bool {
        let mut guard = self.inner.lock().expect("video queue mutex poisoned");
        let cap = guard.stats.capacity;

        loop {
            if guard.closed {
                return false;
            }
            if guard.items.len() < cap {
                break;
            }

            // If a keyframe arrives while saturated, flush stale pre-IDR packets safely!
            if let VideoQueueItem::Packet(ref mut pkt) = item
                && pkt.is_key_frame
            {
                let mut latest_session: Option<SessionPacket> = None;
                let mut dropped = 0u64;
                while let Some(old) = guard.items.pop_front() {
                    match old {
                        VideoQueueItem::Session(s) => latest_session = Some(s),
                        VideoQueueItem::Packet(_) => dropped += 1,
                    }
                }
                guard.stats.dropped_gop_packets += dropped;
                guard.stats.idr_flushes += 1;

                if let Some(s) = latest_session {
                    guard.items.push_back(VideoQueueItem::Session(s));
                }
                // Ensure H.264/H.265 IDR after a flush has cached SPS/PPS/VPS if not already prepended.
                if matches!(pkt.codec, VideoCodec::H264 | VideoCodec::H265)
                    && let Some(cfg) = guard.latest_config.as_ref()
                    && !pkt.data.starts_with(cfg)
                {
                    let mut prefixed = Vec::with_capacity(cfg.len() + pkt.data.len());
                    prefixed.extend_from_slice(cfg);
                    prefixed.extend_from_slice(&pkt.data);
                    pkt.data = prefixed;
                }
                break;
            }

            guard = self
                .not_full
                .wait(guard)
                .expect("video queue mutex poisoned");
        }

        if matches!(item, VideoQueueItem::Packet(_)) {
            guard.stats.enqueued_packets += 1;
        }
        guard.items.push_back(item);
        let len = guard.items.len();
        guard.stats.current_occupancy = len;
        if len > guard.stats.max_occupancy {
            guard.stats.max_occupancy = len;
        }
        self.not_empty.notify_one();
        true
    }

    /// Blocks until the next item is available, or returns `None` when closed and empty.
    pub fn pop(&self) -> Option<VideoQueueItem> {
        let mut guard = self.inner.lock().expect("video queue mutex poisoned");
        loop {
            if let Some(item) = guard.items.pop_front() {
                guard.stats.current_occupancy = guard.items.len();
                self.not_full.notify_one();
                return Some(item);
            }
            if guard.closed {
                return None;
            }
            guard = self
                .not_empty
                .wait(guard)
                .expect("video queue mutex poisoned");
        }
    }

    /// Closes the queue and wakes all waiting producers/consumers immediately.
    pub fn close(&self) {
        let mut guard = self.inner.lock().expect("video queue mutex poisoned");
        guard.closed = true;
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }

    pub fn stats(&self) -> VideoQueueStats {
        let guard = self.inner.lock().expect("video queue mutex poisoned");
        guard.stats
    }
}
