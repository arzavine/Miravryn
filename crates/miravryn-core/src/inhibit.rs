use crate::MiravrynError;

#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};

pub(crate) struct ScreenInhibitor {
    #[cfg(windows)]
    previous: windows::Win32::System::Power::EXECUTION_STATE,
    #[cfg(not(windows))]
    child: Child,
}

impl ScreenInhibitor {
    pub(crate) fn new() -> Result<Self, MiravrynError> {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{
                ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState,
            };
            // SAFETY: flags are valid and the guard is released on the session thread.
            let previous = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED) };
            if previous.0 == 0 {
                return Err(inhibit_error(std::io::Error::last_os_error()));
            }
            Ok(Self { previous })
        }
        #[cfg(not(windows))]
        {
            #[cfg(target_os = "macos")]
            let mut command = {
                let mut command = Command::new("/usr/bin/caffeinate");
                command.args(["-d", "-w", &std::process::id().to_string()]);
                command
            };
            #[cfg(not(target_os = "macos"))]
            let mut command = {
                let mut command = Command::new("systemd-inhibit");
                command.args([
                    "--what=idle",
                    "--mode=block",
                    "--who=Miravryn",
                    "--why=Android display session",
                    "cat",
                ]);
                command
            };
            let child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .map_err(inhibit_error)?;
            Ok(Self { child })
        }
    }
}

impl Drop for ScreenInhibitor {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
            // SAFETY: restoring the state returned by the Win32 API on the same thread.
            unsafe { SetThreadExecutionState(self.previous | ES_CONTINUOUS) };
        }
        #[cfg(not(windows))]
        {
            drop(self.child.stdin.take());
            #[cfg(target_os = "macos")]
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn inhibit_error(error: std::io::Error) -> MiravrynError {
    MiravrynError::Config(format!("could not inhibit the host screensaver: {error}"))
}
