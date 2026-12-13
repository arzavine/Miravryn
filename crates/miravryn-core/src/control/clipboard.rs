use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use miravryn_protocol::{
    ControlMsg, CopyKey, DeviceMsg, control::CLIPBOARD_TEXT_MAX_LEN,
    validation::utf8_truncation_index,
};
use tracing::{debug, warn};

use super::channel::ControlSender;
use super::keycodes::chunk_inject_text;

pub trait ClipboardBridge: Send + Sync {
    fn get_text(&mut self) -> Result<Option<String>, String>;
    fn set_text(&mut self, text: &str) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct ArboardClipboard;

impl ClipboardBridge for ArboardClipboard {
    fn get_text(&mut self) -> Result<Option<String>, String> {
        let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        match cb.get_text() {
            Ok(s) => Ok(Some(s)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<(), String> {
        let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        cb.set_text(text).map_err(|e| e.to_string())
    }
}

struct ClipboardState {
    bridge: Box<dyn ClipboardBridge>,
    last_synced_text: Option<String>,
    next_sequence: u64,
    last_acked_sequence: Option<u64>,
}

impl std::fmt::Debug for ClipboardState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardState")
            .field("has_last_synced", &self.last_synced_text.is_some())
            .field("next_sequence", &self.next_sequence)
            .field("last_acked_sequence", &self.last_acked_sequence)
            .finish()
    }
}

/// Manages bidirectional desktop <-> Android clipboard synchronization with infinite-loop
/// suppression, sequence/ack tracking, bounded UTF-8 truncation, and zero content logging.
pub struct ClipboardManager {
    autosync: bool,
    legacy_paste: bool,
    state: Mutex<ClipboardState>,
    ack_cv: Condvar,
}

impl std::fmt::Debug for ClipboardManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardManager")
            .field("autosync", &self.autosync)
            .field("legacy_paste", &self.legacy_paste)
            .finish()
    }
}

impl ClipboardManager {
    pub fn new(autosync: bool, legacy_paste: bool) -> Self {
        Self::with_bridge(autosync, legacy_paste, Box::new(ArboardClipboard))
    }

    pub fn with_bridge(
        autosync: bool,
        legacy_paste: bool,
        bridge: Box<dyn ClipboardBridge>,
    ) -> Self {
        Self {
            autosync,
            legacy_paste,
            state: Mutex::new(ClipboardState {
                bridge,
                last_synced_text: None,
                next_sequence: 1,
                last_acked_sequence: None,
            }),
            ack_cv: Condvar::new(),
        }
    }

    pub fn autosync_enabled(&self) -> bool {
        self.autosync
    }

    pub fn legacy_paste_enabled(&self) -> bool {
        self.legacy_paste
    }

    /// Handles a `DeviceMsg` arriving from Android. Never logs clipboard text contents.
    pub fn handle_device_msg(&self, msg: DeviceMsg) {
        match msg {
            DeviceMsg::Clipboard { text } => {
                if !self.autosync {
                    // When autosync is disabled, explicit MOD+C / MOD+X still refreshes the desktop clipboard
                    // if requested by the server, or skips if empty. Keep loop-guard state updated.
                }
                if text.is_empty() {
                    return;
                }
                let byte_len = text.len();
                let mut guard = match self.state.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                if guard.last_synced_text.as_deref() == Some(text.as_str()) {
                    debug!("Skipped redundant device clipboard update ({byte_len} bytes)");
                    return;
                }
                match guard.bridge.get_text() {
                    Ok(Some(existing)) if existing == text => {
                        guard.last_synced_text = Some(text);
                        debug!("Desktop clipboard already matches device ({byte_len} bytes)");
                        return;
                    }
                    _ => {}
                }
                if let Err(e) = guard.bridge.set_text(&text) {
                    warn!("Failed updating desktop clipboard ({byte_len} bytes): {e}");
                    return;
                }
                guard.last_synced_text = Some(text);
                debug!("Updated desktop clipboard from Android ({byte_len} bytes)");
            }
            DeviceMsg::AckClipboard { sequence } => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.last_acked_sequence = Some(sequence);
                    self.ack_cv.notify_all();
                }
                debug!("Received Android clipboard ack seq={sequence}");
            }
            DeviceMsg::UhidOutput { id, data } => {
                debug!(
                    "Ignored UHID output id={id} len={} (UHID deferred)",
                    data.len()
                );
            }
            // Handled by the level sync worker.
            DeviceMsg::Volume { .. } | DeviceMsg::Brightness { .. } => {}
        }
    }

    /// Sends `GetClipboard` (triggered by `MOD+C` / `MOD+X`).
    pub fn request_device_clipboard(&self, sender: &ControlSender, copy_key: CopyKey) {
        let _ = sender.send_priority(ControlMsg::GetClipboard { copy_key });
    }

    /// Pushes desktop clipboard text to Android. Returns `Ok(Some(seq))` when `wait_ack` is true
    /// and a new `SetClipboard` packet was transmitted (or `Ok(None)` when skipped/no-ack).
    pub fn push_desktop_clipboard(
        &self,
        sender: &ControlSender,
        paste: bool,
        request_ack: bool,
        force_even_if_equal: bool,
    ) -> Option<u64> {
        let mut guard = self.state.lock().ok()?;
        let raw_text = match guard.bridge.get_text() {
            Ok(Some(t)) if !t.is_empty() => t,
            Ok(_) => return None,
            Err(e) => {
                warn!("Could not read desktop clipboard: {e}");
                return None;
            }
        };

        let cut = utf8_truncation_index(&raw_text, CLIPBOARD_TEXT_MAX_LEN);
        if cut == 0 {
            return None;
        }
        let text = if cut < raw_text.len() {
            warn!(
                "Truncated oversized clipboard payload from {} to {} bytes",
                raw_text.len(),
                cut
            );
            raw_text[..cut].to_owned()
        } else {
            raw_text
        };

        if !force_even_if_equal && guard.last_synced_text.as_deref() == Some(text.as_str()) {
            debug!(
                "Skipped redundant desktop->Android clipboard sync ({} bytes)",
                text.len()
            );
            return None;
        }

        let sequence = if request_ack {
            let seq = guard.next_sequence;
            guard.next_sequence = guard.next_sequence.wrapping_add(1).max(1);
            seq
        } else {
            0
        };
        let byte_len = text.len();
        guard.last_synced_text = Some(text.clone());
        drop(guard);

        let msg = ControlMsg::SetClipboard {
            sequence,
            paste,
            text,
        };
        if !sender.send_priority(msg) {
            warn!("Failed queuing SetClipboard ({byte_len} bytes)");
            return None;
        }
        debug!("Queued SetClipboard ({byte_len} bytes, paste={paste}, seq={sequence})");
        if request_ack && sequence != 0 {
            Some(sequence)
        } else {
            None
        }
    }

    /// Injects desktop clipboard as `InjectText` keystrokes (`--legacy-paste` or `MOD+Shift+V`).
    pub fn paste_legacy_text(&self, sender: &ControlSender) -> bool {
        let text = {
            let mut guard = match self.state.lock() {
                Ok(g) => g,
                Err(_) => return false,
            };
            match guard.bridge.get_text() {
                Ok(Some(t)) if !t.is_empty() => t,
                Ok(_) => return false,
                Err(e) => {
                    warn!("Could not read desktop clipboard for legacy paste: {e}");
                    return false;
                }
            }
        };
        let byte_len = text.len();
        for msg in chunk_inject_text(&text) {
            if !sender.send_priority(msg) {
                return false;
            }
        }
        debug!("Queued legacy InjectText paste ({byte_len} bytes)");
        true
    }

    /// Waits briefly for `AckClipboard { sequence }` before injecting `Ctrl+V` on Android.
    pub fn wait_for_ack(&self, sequence: u64, timeout: Duration) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(acked) = guard.last_acked_sequence
                && acked >= sequence
            {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let rem = deadline.saturating_duration_since(now);
            let (new_guard, wait_res) = match self.ack_cv.wait_timeout(guard, rem) {
                Ok(pair) => pair,
                Err(_) => return false,
            };
            guard = new_guard;
            if wait_res.timed_out() {
                return guard
                    .last_acked_sequence
                    .is_some_and(|acked| acked >= sequence);
            }
        }
    }
}

pub type SharedClipboardManager = Arc<ClipboardManager>;
