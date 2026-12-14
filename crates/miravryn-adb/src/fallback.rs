use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::error::AdbError;

/// Safe subprocess wrapper around the external `adb` binary used strictly for daemon startup
/// (`adb start-server`) or explicit fallback operations—never constructing shell command strings.
#[derive(Debug, Clone)]
pub struct AdbCliFallback {
    executable: OsString,
}

impl AdbCliFallback {
    /// Resolves `ADB`, the packaged sibling, the local Windows staging runtime for Cargo
    /// builds, then `adb` on `PATH`.
    pub fn resolve() -> Self {
        let exe = std::env::current_exe().ok();
        let executable = resolve_executable(
            std::env::var_os("ADB"),
            exe.as_deref().and_then(Path::parent),
        );
        Self { executable }
    }

    pub fn with_executable(path: PathBuf) -> Self {
        Self {
            executable: path.into_os_string(),
        }
    }

    pub fn executable(&self) -> &OsString {
        &self.executable
    }

    /// Starts the local ADB server daemon cleanly if not already running.
    ///
    /// On Windows, calls Win32 `CreateProcessW` directly with `bInheritHandles = FALSE` and
    /// `CREATE_NO_WINDOW | DETACHED_PROCESS` (eliminating PowerShell startup latency while ensuring
    /// the long-lived `adb fork-server` daemon never inherits caller stdout/stderr pipes), then
    /// polls `127.0.0.1:5037` at 25 ms intervals for up to 10s.
    pub fn start_server(&self) -> Result<(), AdbError> {
        #[cfg(windows)]
        {
            if let Ok(()) = spawn_detached_adb_start_server_win32(&self.executable) {
                let client = crate::client::AdbClient::with_default_endpoint();
                for _ in 0..400 {
                    if client.host_version().is_ok() {
                        return Ok(());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                return Err(AdbError::CliFailed {
                    cmd: "start-server".to_owned(),
                    code: None,
                    stderr: "ADB daemon did not become ready on 127.0.0.1:5037 within 10s"
                        .to_owned(),
                });
            }
        }

        let mut cmd = Command::new(&self.executable);
        cmd.arg("start-server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
        }
        let status = cmd.status().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AdbError::AdbExecutableMissing
            } else {
                AdbError::Io {
                    endpoint: self.executable.to_string_lossy().into_owned(),
                    source: e,
                }
            }
        })?;
        if !status.success() {
            return Err(AdbError::CliFailed {
                cmd: "start-server".to_owned(),
                code: status.code(),
                stderr: "adb start-server exited with non-zero status".to_owned(),
            });
        }
        Ok(())
    }

    /// Runs `adb -s <serial> devices -l` or another fixed `argv` invocation safely without shell interpolation.
    pub fn run_device_args(&self, serial: &str, args: &[&str]) -> Result<String, AdbError> {
        if serial.is_empty() || serial.bytes().any(|b| b == 0) {
            return Err(AdbError::InvalidArgument(
                "empty or invalid serial".to_owned(),
            ));
        }
        let mut full = Vec::with_capacity(2 + args.len());
        full.push("-s");
        full.push(serial);
        full.extend_from_slice(args);
        let out = self.run_args(&full)?;
        if !out.status.success() {
            return Err(AdbError::CliFailed {
                cmd: args.join(" "),
                code: out.status.code(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Runs `adb -s <serial> install -r <apk_path>` using fixed `argv` entries without shell parsing.
    pub fn install_apk(
        &self,
        serial: &str,
        apk_path: &std::path::Path,
    ) -> Result<String, AdbError> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        self.install_apk_cancellable(serial, apk_path, &cancel)
    }

    /// Runs `adb -s <serial> install -r <apk_path>` while polling `cancel` so a queued/active
    /// APK install can be terminated cleanly on user cancellation.
    pub fn install_apk_cancellable(
        &self,
        serial: &str,
        apk_path: &std::path::Path,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<String, AdbError> {
        if serial.is_empty() || serial.bytes().any(|b| b == 0) {
            return Err(AdbError::InvalidArgument(
                "empty or invalid serial".to_owned(),
            ));
        }
        let mut cmd = Command::new(&self.executable);
        cmd.arg("-s")
            .arg(serial)
            .arg("install")
            .arg("-r")
            .arg(apk_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AdbError::AdbExecutableMissing
            } else {
                AdbError::Io {
                    endpoint: self.executable.to_string_lossy().into_owned(),
                    source: e,
                }
            }
        })?;

        loop {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AdbError::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(_status)) => break,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(40)),
                Err(e) => {
                    return Err(AdbError::Io {
                        endpoint: self.executable.to_string_lossy().into_owned(),
                        source: e,
                    });
                }
            }
        }

        let out = child.wait_with_output().map_err(|e| AdbError::Io {
            endpoint: self.executable.to_string_lossy().into_owned(),
            source: e,
        })?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let trimmed = combined.trim();
        if !out.status.success() || trimmed.contains("Failure") {
            return Err(AdbError::CliFailed {
                cmd: "install -r".to_owned(),
                code: out.status.code(),
                stderr: trimmed.to_owned(),
            });
        }
        Ok(trimmed.to_owned())
    }

    fn run_args(&self, args: &[&str]) -> Result<std::process::Output, AdbError> {
        let mut cmd = Command::new(&self.executable);
        cmd.args(args);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.output().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AdbError::AdbExecutableMissing
            } else {
                AdbError::Io {
                    endpoint: self.executable.to_string_lossy().into_owned(),
                    source: e,
                }
            }
        })
    }
}

fn resolve_executable(env: Option<OsString>, exe_dir: Option<&Path>) -> OsString {
    if let Some(path) = env.filter(|value| !value.is_empty()) {
        return path;
    }
    let name = format!("adb{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = exe_dir {
        let sibling = dir.join(name);
        if sibling.is_file() {
            return sibling.into_os_string();
        }
        #[cfg(windows)]
        if let Some(workspace) = dir
            .ancestors()
            .skip(1)
            .take(2)
            .find(|parent| parent.file_name().is_some_and(|name| name == "target"))
            .and_then(Path::parent)
        {
            let staged = workspace.join("dist/windows/stage/Miravryn/adb.exe");
            if staged.is_file() {
                return staged.into_os_string();
            }
        }
    }
    OsString::from("adb")
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn spawn_detached_adb_start_server_win32(exe: &std::ffi::OsStr) -> Result<(), AdbError> {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateProcessW, DETACHED_PROCESS,
        PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let mut cmd_os = format_win32_start_server_cmdline(exe);
    let _ = &mut cmd_os;
    let mut cmd_wide: Vec<u16> = cmd_os.encode_wide().chain(std::iter::once(0)).collect();

    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: 0,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let flags = CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;

    // SAFETY: Valid null-terminated UTF-16 command line (`lpCommandLine` mutable as required by Win32)
    // with `bInheritHandles = false` so caller pipes cannot leak into `adb fork-server`.
    let res = unsafe {
        CreateProcessW(
            PCWSTR::null(),
            PWSTR::from_raw(cmd_wide.as_mut_ptr()),
            None,
            None,
            false,
            flags,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        )
    };
    if let Err(err) = res {
        return Err(AdbError::CliFailed {
            cmd: "start-server".to_owned(),
            code: Some(err.code().0),
            stderr: format!("CreateProcessW failed: {err}"),
        });
    }
    // SAFETY: Handles returned by succeeded `CreateProcessW` are valid and closed immediately.
    unsafe {
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Ok(())
}

#[cfg(windows)]
fn format_win32_start_server_cmdline(exe: &std::ffi::OsStr) -> OsString {
    let exe_str = exe.to_string_lossy();
    let mut cmd_os = OsString::from("\"");
    cmd_os.push(exe_str.as_ref());
    cmd_os.push("\" start-server");
    cmd_os
}

#[cfg(all(test, windows))]
mod tests {
    use super::format_win32_start_server_cmdline;
    use std::ffi::OsStr;

    #[test]
    fn win32_start_server_cmdline_quotes_path_with_spaces() {
        let formatted = format_win32_start_server_cmdline(OsStr::new(
            r"D:\Program Files\Android\platform-tools\adb.exe",
        ));
        assert_eq!(
            formatted.to_string_lossy(),
            "\"D:\\Program Files\\Android\\platform-tools\\adb.exe\" start-server"
        );
    }

    #[test]
    fn adb_resolution_prefers_env_then_bundled_then_staged_then_path() {
        let workspace = std::env::temp_dir().join(format!("miravryn adb {}", std::process::id()));
        let dir = workspace.join("target/release");
        std::fs::create_dir_all(&dir).unwrap();
        let resolve = super::resolve_executable;
        assert_eq!(resolve(None, Some(&dir)), "adb");
        let staged = workspace.join("dist/windows/stage/Miravryn/adb.exe");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"").unwrap();
        assert_eq!(resolve(None, Some(&dir)), staged.as_os_str());
        let triple_dir = workspace.join("target/x86_64-pc-windows-msvc/release");
        assert_eq!(resolve(None, Some(&triple_dir)), staged.as_os_str());
        assert_eq!(
            resolve(None, Some(&workspace.join("unrelated/release"))),
            "adb"
        );
        let bundled = dir.join(format!("adb{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&bundled, b"").unwrap();
        assert_eq!(resolve(Some("".into()), Some(&dir)), bundled.as_os_str());
        assert_eq!(resolve(Some("custom-adb".into()), Some(&dir)), "custom-adb");
        std::fs::remove_dir_all(&workspace).unwrap();
    }
}
