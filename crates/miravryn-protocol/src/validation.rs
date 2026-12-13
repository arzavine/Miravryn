use crate::error::ProtocolError;

/// 31-bit non-negative session correlation identifier (`-1` allowed for legacy `scrcpy` socket name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scid(i32);

impl Scid {
    /// Creates a validated SCID (`-1` or `0..=0x7fff_ffff`).
    pub fn new(raw: i32) -> Result<Self, ProtocolError> {
        if raw < -1 {
            return Err(ProtocolError::InvalidScid(i64::from(raw)));
        }
        Ok(Self(raw))
    }

    pub fn raw(self) -> i32 {
        self.0
    }

    /// Formats the hex value expected by Android `Server.java` (`-1` -> `-1`, otherwise `%08x`).
    pub fn as_server_arg(self) -> String {
        if self.0 < 0 {
            "-1".to_owned()
        } else {
            format!("{:08x}", self.0)
        }
    }

    /// Returns the Linux abstract socket name (`scrcpy_<8hex>` or `scrcpy` for `-1`).
    pub fn abstract_socket_name(self) -> String {
        if self.0 < 0 {
            "scrcpy".to_owned()
        } else {
            format!("scrcpy_{:08x}", self.0)
        }
    }
}

/// Validates desktop-supplied server parameters against an explicit allowlist so
/// shell metacharacters cannot reach `adb shell app_process`.
pub fn validate_server_arg(arg: &str) -> Result<(), ProtocolError> {
    if arg.is_empty() {
        return Err(ProtocolError::InvalidServerArg {
            value: arg.to_owned(),
        });
    }
    let valid = arg.bytes().all(|b| {
        matches!(
            b,
            b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'_'
                | b'.'
                | b':'
                | b'/'
                | b'@'
                | b'='
                | b','
                | b'+'
                | b'%'
                | b'-'
        )
    });
    if !valid {
        return Err(ProtocolError::InvalidServerArg {
            value: arg.to_owned(),
        });
    }
    Ok(())
}

/// Returns the byte index inside `s` at or below `max_bytes` on a valid UTF-8 boundary.
pub fn utf8_truncation_index(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}
