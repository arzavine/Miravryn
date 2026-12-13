//! Desktop-to-Android control, input injection, clipboard synchronization, and file drop.

pub mod brightness;
pub mod channel;
pub mod clipboard;
pub mod file_drop;
pub(crate) mod gamepad;
pub(crate) mod hid;
pub mod input;
pub mod keycodes;
pub mod level_sync;

pub use brightness::{BrightnessDeltaMapper, BrightnessKeyDedup, HostBrightnessMonitor};
pub use channel::{ControlChannelHandle, ControlSender};
pub use clipboard::{ArboardClipboard, ClipboardBridge, ClipboardManager};
pub use file_drop::{
    FileDropStats, FileDropWorker, TransferRegistry, classify_dropped_path,
    sanitize_remote_filename,
};
pub use input::{
    InputConfig, InputManager, KeyboardMode, MouseBinding, MouseBindingSet, MouseBindings,
    MouseMode, ShortcutMods, TouchpadScrollState, parse_keyboard_mode, parse_mouse_bind,
    parse_mouse_mode, parse_shortcut_mods,
};
pub use level_sync::{LevelSyncWorker, LevelTracker, PhoneLevels};
