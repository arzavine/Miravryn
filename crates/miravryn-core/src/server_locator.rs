use std::path::{Path, PathBuf};

use crate::error::MiravrynError;

const SERVER_FILE_NAME: &str = "miravryn-server.jar";

/// Resolves the Android server DEX JAR in strict precedence order:
/// 1. Explicit config / `MIRAVRYN_SERVER_PATH`
/// 2. Compatibility fallback `SCRCPY_SERVER_PATH`
/// 3. Alongside the current executable (`miravryn-server.jar`)
/// 4. Development workspace build artifact, when the executable runs from that workspace's `target`
pub fn resolve_server_jar(explicit_override: Option<&PathBuf>) -> Result<PathBuf, MiravrynError> {
    let mut searched = Vec::new();

    if let Some(p) = explicit_override {
        if p.is_file() {
            return Ok(p.clone());
        }
        searched.push(p.display().to_string());
    }

    for var in ["MIRAVRYN_SERVER_PATH", "SCRCPY_SERVER_PATH"] {
        if let Some(val) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            let p = PathBuf::from(val);
            if p.is_file() {
                return Ok(p);
            }
            searched.push(format!("{var}={}", p.display()));
        }
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(SERVER_FILE_NAME);
        if sibling.is_file() {
            return Ok(sibling);
        }
        searched.push(sibling.display().to_string());
    }

    if let Some(dev_candidate) = std::env::current_exe()
        .ok()
        .and_then(|exe| workspace_server_jar(&exe))
    {
        if dev_candidate.is_file() {
            return Ok(dev_candidate);
        }
        searched.push(dev_candidate.display().to_string());
    }

    Err(MiravrynError::ServerArtifactMissing(format!(
        "searched: {}",
        searched.join("; ")
    )))
}

/// Derived at run time so that no build-machine path is compiled into distributed binaries.
fn workspace_server_jar(exe: &Path) -> Option<PathBuf> {
    let root = exe
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "target"))?
        .parent()?;
    Some(
        root.join("android/server/build/outputs")
            .join(SERVER_FILE_NAME),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_jar_is_only_derived_for_executables_under_target() {
        assert_eq!(
            workspace_server_jar(Path::new("repo/target/release/miravryn.exe")),
            Some(PathBuf::from("repo").join("android/server/build/outputs").join(SERVER_FILE_NAME))
        );
        assert_eq!(workspace_server_jar(Path::new("Programs/Miravryn/miravryn.exe")), None);
    }
}
