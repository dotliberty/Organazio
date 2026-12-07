//! Локальные ярлыки и запуск. Никаких командных строк из каталога приложений.
use super::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct App {
    pub name: String,
    pub path: PathBuf,
}

fn allowed(path: &Path) -> bool {
    path.is_absolute()
        && !path.to_string_lossy().starts_with(r"\\")
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk"))
}

pub(super) fn scan() -> Receiver<Vec<App>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut apps = Vec::new();
        let mut budget = 8192usize;
        for root in [std::env::var_os("APPDATA"), std::env::var_os("PROGRAMDATA")]
            .into_iter()
            .flatten()
        {
            collect(
                &PathBuf::from(root).join("Microsoft/Windows/Start Menu/Programs"),
                0,
                &mut budget,
                &mut apps,
            );
        }
        apps.sort_by_key(|a| a.name.to_lowercase());
        apps.dedup_by(|a, b| a.path == b.path);
        let _ = tx.send(apps);
    });
    rx
}

fn collect(root: &Path, depth: usize, budget: &mut usize, apps: &mut Vec<App>) {
    if depth > 8 || *budget == 0 {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return;
    };
    // Windows FILE_ATTRIBUTE_REPARSE_POINT: не следуем junction и symlink.
    use std::os::windows::fs::MetadataExt;
    if meta.file_attributes() & 0x400 != 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_attributes() & 0x400 != 0 {
            continue;
        }
        let path = entry.path();
        if meta.is_dir() {
            collect(&path, depth + 1, budget, apps);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            if let Some(name) = path.file_stem().and_then(|n| n.to_str()) {
                apps.push(App {
                    name: name.to_owned(),
                    path,
                });
            }
        }
    }
}

fn personal_path() -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA недоступен")?;
    Ok(PathBuf::from(root)
        .join("Organazio")
        .join("magic-place-apps.json"))
}

fn parse_personal(text: &str) -> Result<Vec<App>, String> {
    let data: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let items = data.as_array().ok_or("Неверный список MagicPlace")?;
    if items.len() > 32 {
        return Err("Не больше 32 собственных приложений".into());
    }
    items
        .iter()
        .map(|value| {
            let path = PathBuf::from(value.as_str().ok_or("Ожидался путь приложения")?);
            if !allowed(&path) || path.as_os_str().len() > 4096 {
                return Err("Нужен абсолютный локальный путь EXE или LNK".into());
            }
            let name = path
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("Приложение")
                .to_owned();
            Ok(App { name, path })
        })
        .collect()
}

pub(super) fn load_personal() -> Result<Vec<App>, String> {
    let path = personal_path()?;
    match std::fs::read(&path) {
        Ok(bytes) if bytes.len() <= 256 * 1024 => {
            parse_personal(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
        }
        Ok(_) => Err("Список MagicPlace слишком большой".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

pub(super) fn save_personal(apps: &[App]) -> Result<(), String> {
    if apps.len() > 32 || apps.iter().any(|a| !allowed(&a.path)) {
        return Err("Допускаются до 32 локальных EXE/LNK".into());
    }
    let path = personal_path()?;
    let parent = path.parent().ok_or("Нет папки настроек")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let data = serde_json::to_vec_pretty(
        &apps
            .iter()
            .map(|a| a.path.to_string_lossy())
            .collect::<Vec<_>>(),
    )
    .map_err(|e| e.to_string())?;
    let temporary = parent.join(format!("magic-place-apps-{}.tmp", unsafe {
        GetCurrentProcessId()
    }));
    std::fs::write(&temporary, data).map_err(|e| e.to_string())?;
    use std::os::windows::ffi::OsStrExt;
    let from: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: завершённые локальные пути, атомарная замена одного файла настроек.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 1 | 8) } == 0 {
        let _ = std::fs::remove_file(temporary);
        return Err(last_error("Сохранение списка MagicPlace"));
    }
    Ok(())
}

#[repr(C)]
struct OpenFileName {
    size: u32,
    owner: Hwnd,
    instance: Handle,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    extension_offset: u16,
    default_extension: *const u16,
    data: isize,
    hook: Handle,
    template: *const u16,
    reserved: Handle,
    reserved2: u32,
    flags_ex: u32,
}

#[repr(C)]
struct ShellExecuteInfo {
    size: u32,
    mask: u32,
    hwnd: Hwnd,
    verb: *const u16,
    file: *const u16,
    parameters: *const u16,
    directory: *const u16,
    show: i32,
    instance: Handle,
    id_list: Handle,
    class: *const u16,
    class_key: Handle,
    hotkey: u32,
    icon: Handle,
    process: Handle,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(info: *mut OpenFileName) -> i32;
    fn CommDlgExtendedError() -> u32;
}
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetProcessId(handle: Handle) -> u32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}

pub(super) fn choose(owner: Hwnd) -> Result<Option<App>, String> {
    let filter: Vec<u16> = "Приложения и ярлыки (*.exe;*.lnk)\0*.exe;*.lnk\0\0"
        .encode_utf16()
        .collect();
    let title = wide("MagicPlace — своё приложение");
    let mut buffer = vec![0u16; 32768];
    // SAFETY: POD-структура и буферы живут весь модальный системный вызов.
    let mut info: OpenFileName = unsafe { std::mem::zeroed() };
    info.size = size_of::<OpenFileName>() as u32;
    info.owner = owner;
    info.filter = filter.as_ptr();
    info.filter_index = 1;
    info.file = buffer.as_mut_ptr();
    info.max_file = buffer.len() as u32;
    info.title = title.as_ptr();
    info.flags = 0x80000 | 0x1000 | 0x800 | 0x8 | 0x100000; // Explorer, existing, no chdir, no link dereference.
    if unsafe { GetOpenFileNameW(&mut info) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("Диалог выбора: {error:#x}"))
        };
    }
    use std::os::windows::ffi::OsStringExt;
    let len = buffer.iter().position(|&n| n == 0).unwrap_or(buffer.len());
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len]));
    if !allowed(&path) || !path.is_file() {
        return Err("Выбери локальное приложение EXE или ярлык LNK".into());
    }
    Ok(Some(App {
        name: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path,
    }))
}

pub(super) struct Launch {
    pub pid: u32,
    process: Handle,
}
#[cfg(test)]
impl Launch {
    pub(super) fn for_test(pid: u32) -> Self {
        Self {
            pid,
            process: null_mut(),
        }
    }
}
impl Drop for Launch {
    fn drop(&mut self) {
        if !self.process.is_null() {
            // SAFETY: принадлежащий нам kernel handle удерживает идентичность процесса.
            unsafe {
                CloseHandle(self.process);
            }
        }
    }
}

pub(super) fn launch(app: &App, owner: Hwnd) -> Result<Launch, String> {
    if !allowed(&app.path) || !app.path.is_file() {
        return Err("Ярлык или приложение недоступны".into());
    }
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = app.path.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb = wide("open");
    // SAFETY: ShellExecute получает путь, не командную строку. Никакого runas.
    let mut info: ShellExecuteInfo = unsafe { std::mem::zeroed() };
    info.size = size_of::<ShellExecuteInfo>() as u32;
    info.mask = 0x40 | 0x400 | 0x100; // NOCLOSEPROCESS, NO_UI, NOASYNC.
    info.hwnd = owner;
    info.verb = verb.as_ptr();
    info.file = path.as_ptr();
    info.show = 1;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(last_error("Запуск приложения"));
    }
    let pid = if info.process.is_null() {
        0
    } else {
        unsafe { GetProcessId(info.process) }
    };
    Ok(Launch {
        pid,
        process: info.process,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_list_accepts_only_local_executable_paths() {
        assert!(parse_personal(r#"["C:\\Apps\\hello.exe","D:\\Links\\hello.lnk"]"#).is_ok());
        for text in [
            r#"["calc.exe"]"#,
            r#"["https://example.com/a.exe"]"#,
            r#"["\\\\server\\a.exe"]"#,
            r#"["C:\\a.cmd"]"#,
            "{}",
            "[42]",
        ] {
            assert!(parse_personal(text).is_err(), "{text}");
        }
    }
    #[test]
    fn native_shell_struct_sizes() {
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<ShellExecuteInfo>(), 112);
            assert_eq!(size_of::<OpenFileName>(), 152);
        }
    }
}
