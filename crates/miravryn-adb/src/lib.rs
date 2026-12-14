#![deny(unsafe_code)]
//! Native Rust ADB smart-socket client (`127.0.0.1:5037`) + subprocess fallback.

pub mod client;
pub mod error;
pub mod fallback;
pub mod parser;
pub mod sync;
pub mod tunnel;
#[cfg(feature = "wireless-discovery")]
pub mod wireless;

pub use client::{AdbClient, AdbClientConfig};
pub use error::AdbError;
pub use fallback::AdbCliFallback;
pub use parser::{AdbDeviceInfo, AdbDeviceState, AdbTransportKind, DeviceSelector};
pub use tunnel::{OwnedTunnel, TunnelDirection, TunnelSpec};
