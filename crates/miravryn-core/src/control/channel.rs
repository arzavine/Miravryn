use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use miravryn_protocol::{ControlMsg, DeviceMsg, DeviceMsgDecode};
use tracing::{debug, trace, warn};

const CONTROL_QUEUE_CAPACITY: usize = 128;
const AMOTION_EVENT_ACTION_MOVE: u8 = 2;

#[derive(Debug)]
struct QueueState {
    items: VecDeque<ControlMsg>,
    closed: bool,
    coalesced_moves: u64,
    dropped_moves: u64,
}

#[derive(Debug)]
struct BoundedControlQueue {
    capacity: usize,
    state: Mutex<QueueState>,
    not_empty: Condvar,
}

impl BoundedControlQueue {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(4),
            state: Mutex::new(QueueState {
                items: VecDeque::with_capacity(capacity.max(4)),
                closed: false,
                coalesced_moves: 0,
                dropped_moves: 0,
            }),
            not_empty: Condvar::new(),
        }
    }

    fn push(&self, msg: ControlMsg, critical: bool) -> bool {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(_) => return false,
        };
        if guard.closed {
            return false;
        }

        if let ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_MOVE,
            pointer_id,
            ..
        } = &msg
            && let Some(pos) = guard.items.iter().rposition(|existing| {
                matches!(
                    existing,
                    ControlMsg::InjectTouchEvent {
                        action: AMOTION_EVENT_ACTION_MOVE,
                        pointer_id: pid,
                        ..
                    } if pid == pointer_id
                )
            })
        {
            guard.items[pos] = msg;
            guard.coalesced_moves += 1;
            self.not_empty.notify_one();
            return true;
        }

        if matches!(msg, ControlMsg::ResizeDisplay { .. }) {
            guard
                .items
                .retain(|item| !matches!(item, ControlMsg::ResizeDisplay { .. }));
        }

        if guard.items.len() >= self.capacity {
            if let Some(move_idx) = guard.items.iter().position(|existing| {
                matches!(
                    existing,
                    ControlMsg::InjectTouchEvent {
                        action: AMOTION_EVENT_ACTION_MOVE,
                        ..
                    }
                )
            }) {
                guard.items.remove(move_idx);
                guard.dropped_moves += 1;
            } else if !critical {
                return false;
            } else {
                // Critical press/release/control event: allow brief overflow rather than leaving keys/touches stuck.
                warn!("Control queue saturated; allowing critical release/control message");
            }
        }

        guard.items.push_back(msg);
        self.not_empty.notify_one();
        true
    }

    fn pop(&self) -> Option<ControlMsg> {
        let mut guard = self.state.lock().ok()?;
        loop {
            if let Some(msg) = guard.items.pop_front() {
                return Some(msg);
            }
            if guard.closed {
                return None;
            }
            guard = self.not_empty.wait(guard).ok()?;
        }
    }

    fn close(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.closed = true;
            self.not_empty.notify_all();
        }
    }

    fn stats(&self) -> (u64, u64) {
        self.state
            .lock()
            .map(|g| (g.coalesced_moves, g.dropped_moves))
            .unwrap_or((0, 0))
    }

    #[cfg(test)]
    fn drain_all(&self) -> Vec<ControlMsg> {
        self.state
            .lock()
            .map(|mut g| g.items.drain(..).collect())
            .unwrap_or_default()
    }
}

/// Cloneable, lock-light handle used by input, clipboard, and file-drop workers to enqueue
/// `ControlMsg` packets toward the Android server without blocking UI/video threads.
#[derive(Clone, Debug)]
pub struct ControlSender {
    queue: Arc<BoundedControlQueue>,
    sent_counter: Arc<AtomicU64>,
}

impl ControlSender {
    pub fn send(&self, msg: ControlMsg) -> bool {
        let is_critical = !matches!(
            msg,
            ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_MOVE,
                ..
            } | ControlMsg::InjectScrollEvent { .. }
                | ControlMsg::ResizeDisplay { .. }
        );
        self.queue.push(msg, is_critical)
    }

    pub fn send_priority(&self, msg: ControlMsg) -> bool {
        self.queue.push(msg, true)
    }

    pub fn messages_sent(&self) -> u64 {
        self.sent_counter.load(Ordering::Relaxed)
    }

    pub fn queue_stats(&self) -> (u64, u64) {
        self.queue.stats()
    }

    pub fn new_test_pair() -> (Self, Arc<dyn Fn() -> Vec<ControlMsg> + Send + Sync>) {
        let queue = Arc::new(BoundedControlQueue::new(CONTROL_QUEUE_CAPACITY));
        let sent_counter = Arc::new(AtomicU64::new(0));
        let q_c = queue.clone();
        let sender = Self {
            queue,
            sent_counter,
        };
        #[cfg(test)]
        let drain = Arc::new(move || q_c.drain_all());
        #[cfg(not(test))]
        let drain = Arc::new(move || {
            let mut out = Vec::new();
            while let Some(m) = {
                let mut g = q_c.state.lock().unwrap();
                g.items.pop_front()
            } {
                out.push(m);
            }
            out
        });
        (sender, drain)
    }
}

pub struct ControlChannelHandle {
    sender: ControlSender,
    cancel_stream: TcpStream,
    stop_flag: Arc<AtomicBool>,
    tx_thread: Option<JoinHandle<()>>,
    rx_thread: Option<JoinHandle<()>>,
    device_msgs_received: Arc<AtomicU64>,
}

impl std::fmt::Debug for ControlChannelHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlChannelHandle")
            .field("messages_sent", &self.sender.messages_sent())
            .field(
                "device_msgs_received",
                &self.device_msgs_received.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl ControlChannelHandle {
    pub fn spawn<F>(
        stream: TcpStream,
        stop_flag: Arc<AtomicBool>,
        on_device_msg: F,
    ) -> std::io::Result<Self>
    where
        F: Fn(DeviceMsg) + Send + Sync + 'static,
    {
        let _ = stream.set_nodelay(true);
        let mut rx_stream = stream.try_clone()?;
        let cancel_stream = stream.try_clone()?;
        let mut tx_stream = stream;

        let queue = Arc::new(BoundedControlQueue::new(CONTROL_QUEUE_CAPACITY));
        let sent_counter = Arc::new(AtomicU64::new(0));
        let device_msgs_received = Arc::new(AtomicU64::new(0));

        let sender = ControlSender {
            queue: queue.clone(),
            sent_counter: sent_counter.clone(),
        };

        let tx_queue = queue.clone();
        let tx_sent = sent_counter.clone();
        let tx_thread = std::thread::Builder::new()
            .name("miravryn-ctrl-tx".to_owned())
            .spawn(move || {
                while let Some(msg) = tx_queue.pop() {
                    match msg.serialize() {
                        Ok(bytes) => {
                            if let Err(e) = tx_stream.write_all(&bytes) {
                                trace!("Control writer closed ({e})");
                                break;
                            }
                            tx_sent.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(e) => {
                            warn!("Dropping unserializable control message: {e}");
                        }
                    }
                }
            })?;

        let rx_stop = stop_flag.clone();
        let rx_count = device_msgs_received.clone();
        let cb: Arc<dyn Fn(DeviceMsg) + Send + Sync> = Arc::new(on_device_msg);
        let rx_thread = std::thread::Builder::new()
            .name("miravryn-ctrl-rx".to_owned())
            .spawn(move || {
                let mut acc = Vec::<u8>::with_capacity(4096);
                let mut chunk = [0u8; 4096];
                while !rx_stop.load(Ordering::Acquire) {
                    match rx_stream.read(&mut chunk) {
                        Ok(0) => {
                            trace!("Control socket reached clean EOF");
                            break;
                        }
                        Ok(n) => {
                            acc.extend_from_slice(&chunk[..n]);
                            loop {
                                match DeviceMsg::deserialize(&acc) {
                                    Ok(DeviceMsgDecode::Incomplete) => break,
                                    Ok(DeviceMsgDecode::Complete { msg, consumed }) => {
                                        rx_count.fetch_add(1, Ordering::Relaxed);
                                        cb(msg);
                                        acc.drain(..consumed);
                                    }
                                    Err(e) => {
                                        warn!("Malformed device control message ({e}); closing control rx");
                                        return;
                                    }
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue;
                        }
                        Err(e) => {
                            trace!("Control reader exiting: {e}");
                            break;
                        }
                    }
                }
            })?;

        Ok(Self {
            sender,
            cancel_stream,
            stop_flag,
            tx_thread: Some(tx_thread),
            rx_thread: Some(rx_thread),
            device_msgs_received,
        })
    }

    pub fn sender(&self) -> ControlSender {
        self.sender.clone()
    }

    pub fn messages_sent(&self) -> u64 {
        self.sender.messages_sent()
    }

    pub fn device_msgs_received(&self) -> u64 {
        self.device_msgs_received.load(Ordering::Relaxed)
    }

    /// Gracefully flushes critical release messages briefly, closes the control queue,
    /// cancels the TCP socket, and joins both I/O threads.
    pub fn shutdown(mut self) {
        self.stop_flag.store(true, Ordering::Release);
        self.sender.queue.close();

        // Give writer a brief window to flush release messages before shutting down TCP socket.
        let deadline = Instant::now() + Duration::from_millis(120);
        while Instant::now() < deadline {
            if let Ok(g) = self.sender.queue.state.lock()
                && g.items.is_empty()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(4));
        }

        let _ = self.cancel_stream.shutdown(Shutdown::Both);
        if let Some(h) = self.tx_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.rx_thread.take() {
            let _ = h.join();
        }
        let (coalesced, dropped) = self.sender.queue.stats();
        debug!(
            "Control channel closed: sent={} recv={} coalesced_moves={} dropped_moves={}",
            self.messages_sent(),
            self.device_msgs_received(),
            coalesced,
            dropped
        );
    }
}
