use std::io;
use thiserror::Error;

/// Maximum ADB status/payload length accepted from smart-socket `4-hex` responses (16 MiB).
pub const MAX_ADB_RESPONSE_LEN: usize = 16 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum AdbError {
    #[error("I/O error talking to ADB daemon at {endpoint}: {source}")]
    Io {
        endpoint: String,
        #[source]
        source: io::Error,
    },

    #[error("ADB daemon returned FAIL: {0}")]
    DaemonFail(String),

    #[error("malformed ADB protocol response: {0}")]
    MalformedResponse(String),

    #[error("ADB response length {len} bytes exceeds safety cap {max} bytes")]
    ResponseTooLarge { len: usize, max: usize },

    #[error("no connected ADB device matching selector")]
    NoDeviceFound,

    #[error("multiple connected ADB devices found ({count}); specify serial (-s), -d, or -e")]
    MultipleDevices { count: usize },

    #[error("device '{serial}' is unauthorized; approve the USB debugging prompt on the phone")]
    DeviceUnauthorized { serial: String },

    #[error("device '{serial}' is {state}; check USB cable or Wi-Fi ADB connection")]
    DeviceNotReady { serial: String, state: String },

    #[error("ADB executable not found (checked ADB env var, the application folder and PATH)")]
    AdbExecutableMissing,

    #[error("ADB command `{cmd}` failed (exit {code:?}): {stderr}")]
    CliFailed {
        cmd: String,
        code: Option<i32>,
        stderr: String,
    },

    #[error("tunnel error: {0}")]
    Tunnel(String),

    #[error("invalid argument passed to ADB: {0}")]
    InvalidArgument(String),

    #[error("ADB operation cancelled")]
    Cancelled,
}
