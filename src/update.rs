//! On-demand update workflow. No background polling and no unsigned execution.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
use crate::distribution::{Manifest, Release, Version, API_LATEST, MAX_SETUP};
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
static BUSY: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
pub fn start_check() {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let result = std::thread::Builder::new()
        .name("organazio-update".into())
        .spawn(|| {
            struct Reset;
            impl Drop for Reset {
                fn drop(&mut self) {
                    BUSY.store(false, Ordering::SeqCst);
                }
            }
            let _reset = Reset;
            if let Err(error) = check() {
                crate::windows::distribution_message(&error, false);
            }
        });
    if let Err(error) = result {
        BUSY.store(false, Ordering::SeqCst);
        crate::windows::distribution_message(&error.to_string(), false);
    }
}

#[cfg(windows)]
fn check() -> Result<(), String> {
    let release = Release::parse(&crate::windows::http_get(API_LATEST, 512 * 1024)?)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    if release.version <= current {
        crate::windows::distribution_message("Установлена актуальная версия Organazio.", false);
        return Ok(());
    }
    let key = option_env!("ORGANAZIO_UPDATE_PUBLIC_KEY_HEX")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!(
            "Доступна версия {}. Автоматическое обновление пока заблокировано: доверенный ключ этой сборки не настроен. Релизы: https://github.com/dotliberty/Organazio/releases",
            release.version.text()
        ))?;
    let manifest_url = release
        .manifest_url
        .ok_or("В релизе нет подписанного манифеста обновления.")?;
    let signature_url = release
        .signature_url
        .ok_or("В релизе нет подписи обновления.")?;
    let bytes = crate::windows::http_get(&manifest_url, 16 * 1024)?;
    let signature = crate::windows::http_get(&signature_url, 1024)?;
    let manifest = Manifest::verify(
        &bytes,
        std::str::from_utf8(&signature).map_err(|e| e.to_string())?,
        key,
        release.version,
    )?;
    let installed = crate::windows::installed_options()?.ok_or(
        "Сначала установи Organazio через Setup. Portable-копия не обновляется автоматически.",
    )?;
    let current_path = std::env::current_exe().map_err(|e| e.to_string())?;
    if current_path != installed.directory.join("organazio.exe") {
        return Err("Эта тестовая или portable-копия не является установленным приложением. Обновление установленной копии не запущено.".into());
    }
    if !crate::windows::distribution_message(
        &format!("Доступна Organazio {}.\nСкачать и открыть установщик обновления?\nПапка и выбор автозапуска будут сохранены.", manifest.version.text()),
        true,
    ) {
        return Ok(());
    }
    let payload = crate::windows::http_get(&manifest.url, MAX_SETUP)?;
    manifest.check_payload(&payload)?;
    let directory = crate::setup::unique_temp()?;
    let path = directory.join(format!("Organazio-Setup-{}.exe", manifest.version.text()));
    crate::setup::write_new(&path, &payload)?;
    if let Err(error) = std::process::Command::new(&path).spawn() {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&directory);
        return Err(error.to_string());
    }
    // The setup runs independently and asks for installation confirmation.
    // It may still be open when this process exits; never remove its executable here.
    Ok(())
}
