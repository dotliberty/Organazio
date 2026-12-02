//! Safe setup orchestration; all native boundaries remain in windows.rs.
#![cfg_attr(not(windows), allow(dead_code))]
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "setup"), allow(dead_code))]
pub struct Options {
    pub directory: PathBuf,
    pub startup: bool,
    pub launch: bool,
}

#[cfg(feature = "setup")]
pub fn default_directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Programs").join("Organazio"))
        .ok_or_else(|| "LOCALAPPDATA is unavailable".into())
}

pub fn unique_temp() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("Organazio-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}

#[cfg(feature = "setup")]
pub fn engine() -> &'static [u8] {
    include_bytes!(concat!(env!("OUT_DIR"), "/setup-engine.bin"))
}

#[cfg(all(windows, feature = "setup"))]
pub fn install(options: Options) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    crate::distribution::validate_directory(&options.directory)?;
    // A displayed destination must not silently redirect through a junction.
    use std::os::windows::fs::MetadataExt;
    for ancestor in options.directory.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_attributes() & 0x400 != 0 => {
                return Err(
                    "Installation through a junction or symbolic link is not supported".into(),
                );
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    if engine().is_empty() {
        return Err("Preview build: no installation payload is embedded".into());
    }
    let installed = crate::windows::installed_options()?;
    if options.directory.exists()
        && installed.as_ref().map(|o| &o.directory) != Some(&options.directory)
        && std::fs::read_dir(&options.directory)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err(
            "Choose an empty folder; this folder is not an owned Organazio installation".into(),
        );
    }
    if let Some(old) = &installed {
        if old.directory != options.directory {
            return Err("Existing installation must be updated in its original folder. Uninstall it before moving".into());
        }
    }
    let temp = unique_temp()?;
    let path = temp.join("engine.exe");
    let result = (|| {
        write_new(&path, engine())?;
        crate::windows::prepare_install(&options.directory)?;
        let status = std::process::Command::new(&path)
            .arg("/S")
            .arg(format!("/STARTUP={}", u8::from(options.startup)))
            // NSIS requires /D to be the unquoted final command-line tail,
            // including when the path contains spaces. The path validator
            // rejects quotes and line breaks before this native raw argument.
            .raw_arg(format!("/D={}", options.directory.display()))
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!(
                "Installation failed (code {:?}); previous executable is retained where possible",
                status.code()
            ));
        }
        if options.launch {
            std::process::Command::new(options.directory.join("organazio.exe"))
                .current_dir(&options.directory)
                .spawn()
                .map_err(|e| format!("Installed, but could not start: {e}"))?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir(temp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_files_never_overwrite_an_existing_file() {
        let directory = unique_temp().unwrap();
        let file = directory.join("owned-test");
        write_new(&file, b"original").unwrap();
        assert!(write_new(&file, b"replacement").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
}
