#[cfg(all(not(windows), not(target_os = "macos")))]
use miravryn_i18n::message;
use miravryn_i18n::tr;

#[cfg(windows)]
pub fn choose_folder() -> Result<Option<String>, String> {
    use windows::Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Shell::{
                FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
                IFileOpenDialog, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
        },
    };

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    // The COM interface and allocated path live on this picker thread.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|err| err.to_string())?;
        let _apartment = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .map_err(|err| err.to_string())?;
        dialog
            .SetOptions(FOS_FORCEFILESYSTEM | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST)
            .map_err(|err| err.to_string())?;
        let title: Vec<u16> = tr("ui.recording_folder_picker")
            .encode_utf16()
            .chain([0])
            .collect();
        dialog
            .SetTitle(windows::core::PCWSTR(title.as_ptr()))
            .map_err(|err| err.to_string())?;
        let mut pid = 0;
        let foreground = GetForegroundWindow();
        GetWindowThreadProcessId(foreground, Some(&mut pid));
        let owner = if pid == std::process::id() {
            foreground
        } else {
            HWND::default()
        };
        if let Err(error) = dialog.Show(owner) {
            return if error.code().0 as u32 == 0x800704c7 {
                Ok(None)
            } else {
                Err(error.to_string())
            };
        }
        let item = dialog.GetResult().map_err(|err| err.to_string())?;
        let path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|err| err.to_string())?;
        let value = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        value.map(Some).map_err(|err| err.to_string())
    }
}

#[cfg(target_os = "macos")]
pub fn choose_folder() -> Result<Option<String>, String> {
    let title = tr("ui.recording_folder_picker")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let result = std::process::Command::new("osascript")
        .args([
            "-e",
            &format!("POSIX path of (choose folder with prompt \"{title}\")"),
        ])
        .output()
        .map_err(|error| error.to_string())?;
    if result.status.success() {
        Ok(Some(
            String::from_utf8_lossy(&result.stdout)
                .trim_end_matches(['\n', '\r'])
                .to_owned(),
        ))
    } else if String::from_utf8_lossy(&result.stderr).contains("(-128)") {
        Ok(None)
    } else {
        Err(String::from_utf8_lossy(&result.stderr).trim().to_owned())
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn choose_folder() -> Result<Option<String>, String> {
    let result = std::process::Command::new("zenity")
        .args([
            "--file-selection",
            "--directory",
            &format!("--title={}", tr("ui.recording_folder_picker")),
        ])
        .output()
        .map_err(|error| {
            message(
                "ui.could.not.open.the.system.picker.enter.a",
                &[("error", &error.to_string())],
            )
        })?;
    match result.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&result.stdout)
                .trim_end_matches(['\n', '\r'])
                .to_owned(),
        )),
        Some(1) => Ok(None),
        _ => Err(tr("ui.could.not.open.the.system.picker.enter.a.2").into()),
    }
}

/// Finds a license document: in the package's `licenses` folder, or in the source workspace when
/// the executable runs from its `target` directory.
pub fn license_document(packaged: &str, source: &str) -> Option<std::path::PathBuf> {
    find_document(&std::env::current_exe().ok()?, packaged, source)
}

fn find_document(
    exe: &std::path::Path,
    packaged: &str,
    source: &str,
) -> Option<std::path::PathBuf> {
    let shipped = exe.parent()?.join("licenses").join(packaged);
    if shipped.exists() {
        return Some(shipped);
    }
    let workspace = exe
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "target"))?
        .parent()?;
    let original = workspace.join(source);
    original.exists().then_some(original)
}

/// Shows a text document or folder with the system viewer.
pub fn open_document(path: &std::path::Path) -> Result<(), String> {
    let program = if cfg!(windows) {
        // Markdown often has no file association on Windows, so name the viewer.
        if path.is_dir() {
            "explorer.exe"
        } else {
            "notepad.exe"
        }
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(drop)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod license_tests {
    use super::find_document;

    #[test]
    fn license_documents_resolve_only_when_present() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("app").join("Miravryn Launcher.exe");
        assert_eq!(find_document(&exe, "GPL-3.0.txt", "LICENSE"), None);
        let shipped = root.path().join("app/licenses/GPL-3.0.txt");
        std::fs::create_dir_all(shipped.parent().unwrap()).unwrap();
        std::fs::write(&shipped, "license").unwrap();
        assert_eq!(find_document(&exe, "GPL-3.0.txt", "LICENSE"), Some(shipped));
    }
}
