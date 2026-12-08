//! Локальные ярлыки и запуск. Никаких командных строк из каталога приложений.
use super::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct App {
    pub name: String,
    pub path: PathBuf,
}

pub(super) fn existing_windows() -> Result<Vec<WindowId>, String> {
    unsafe extern "system" fn visit(hwnd: Hwnd, data: isize) -> i32 {
        // SAFETY: синхронное перечисление, только HWND/PID, без чтения содержимого.
        unsafe {
            let windows = &mut *(data as *mut Vec<WindowId>);
            let mut pid = 0;
            if GetWindowThreadProcessId(hwnd, &mut pid) != 0 {
                windows.push(WindowId {
                    hwnd: hwnd as isize,
                    pid,
                });
            }
        }
        1
    }
    let mut windows = Vec::new();
    if unsafe { EnumWindows(visit, (&mut windows as *mut Vec<WindowId>) as isize) } == 0 {
        return Err(last_error("Снимок существующих окон перед запуском"));
    }
    Ok(windows)
}

fn allowed(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk"))
}

fn shell_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    // Shell32, в отличие от std::fs, не принимает '/' в локальном пути.
    let normalized: PathBuf = path.components().collect();
    normalized
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect()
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
                &PathBuf::from(root).join(r"Microsoft\Windows\Start Menu\Programs"),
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
struct ShellFileInfo {
    icon: Handle,
    index: i32,
    attributes: u32,
    display_name: [u16; 260],
    type_name: [u16; 80],
}

pub(super) struct Icon(Handle);

impl Icon {
    pub(super) fn load(app: &App) -> Self {
        let path = shell_path(&app.path);
        // SAFETY: локальный путь и выходной буфер правильного размера.
        unsafe {
            let mut info: ShellFileInfo = std::mem::zeroed();
            SHGetFileInfoW(
                path.as_ptr(),
                0,
                &mut info,
                size_of::<ShellFileInfo>() as u32,
                0x100,
            );
            Self(info.icon)
        }
    }

    pub(super) unsafe fn draw(&self, dc: Handle, rect: Rect) -> bool {
        // SAFETY: заимствованный DC, принадлежащая нам иконка и положительный размер.
        !self.0.is_null()
            && unsafe {
                DrawIconEx(
                    dc,
                    rect.left,
                    rect.top,
                    self.0,
                    rect.width(),
                    rect.height(),
                    0,
                    null_mut(),
                    3,
                ) != 0
            }
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: SHGFI_ICON передал владение этим HICON.
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }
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

#[link(name = "user32")]
extern "system" {
    fn CreatePopupMenu() -> Handle;
    fn AppendMenuW(menu: Handle, flags: u32, id: usize, text: *const u16) -> i32;
    fn DestroyMenu(menu: Handle) -> i32;
    fn TrackPopupMenu(
        menu: Handle,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        owner: Hwnd,
        rect: *const Rect,
    ) -> i32;
    fn DrawIconEx(
        dc: Handle,
        x: i32,
        y: i32,
        icon: Handle,
        width: i32,
        height: i32,
        step: u32,
        brush: Handle,
        flags: u32,
    ) -> i32;
    fn DestroyIcon(icon: Handle) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    fn SHGetFileInfoW(
        path: *const u16,
        attributes: u32,
        info: *mut ShellFileInfo,
        size: u32,
        flags: u32,
    ) -> usize;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetProcessId(handle: Handle) -> u32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}

struct Menu(Handle);
impl Menu {
    fn new() -> Result<Self, String> {
        let handle = unsafe { CreatePopupMenu() };
        if handle.is_null() {
            Err(last_error("Меню «Пуск»"))
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: корневое меню владеет также присоединёнными подменю.
        unsafe {
            DestroyMenu(self.0);
        }
    }
}

pub(super) fn choose(owner: Hwnd, apps: &[App]) -> Result<Option<App>, String> {
    if apps.is_empty() {
        return Err("Ярлыки «Пуска» ещё не доступны".into());
    }
    let menu = Menu::new()?;
    for (group, chunk) in apps.chunks(24).enumerate() {
        let submenu = Menu::new()?;
        for (index, app) in chunk.iter().enumerate() {
            let label = wide(&app.name.replace('&', "&&"));
            if unsafe { AppendMenuW(submenu.0, 0, group * 24 + index + 1, label.as_ptr()) } == 0 {
                return Err(last_error("Пункт приложения"));
            }
        }
        let label = wide(
            &format!("{} — {}", chunk[0].name, chunk[chunk.len() - 1].name).replace('&', "&&"),
        );
        if unsafe { AppendMenuW(menu.0, 0x10, submenu.0 as usize, label.as_ptr()) } == 0 {
            return Err(last_error("Группа приложений"));
        }
        std::mem::forget(submenu); // Владение перешло корневому меню.
    }
    let mut cursor = Point::default();
    if unsafe { GetCursorPos(&mut cursor) } == 0 {
        return Err(last_error("Положение меню"));
    }
    // Системному popup нужен foreground-владелец для нормальной отмены по клику снаружи.
    // Это только явное открытие «+»; обычные иконки панель не активируют.
    let previous = unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        WindowId {
            hwnd: hwnd as isize,
            pid,
        }
    };
    if unsafe { SetForegroundWindow(owner) } == 0 {
        return Err("Windows не разрешила открыть меню приложений".into());
    }
    // SAFETY: синхронное меню только нашего HWND; возвращает ID, а не WM_COMMAND.
    let selected = unsafe {
        TrackPopupMenu(
            menu.0,
            0x100 | 0x80 | 0x2,
            cursor.x,
            cursor.y,
            0,
            owner,
            null(),
        )
    };
    unsafe {
        PostMessageW(owner, 0, 0, 0);
        if GetForegroundWindow() == owner && previous.live() {
            SetForegroundWindow(previous.handle());
        }
    }
    Ok(selected
        .checked_sub(1)
        .and_then(|i| apps.get(i as usize))
        .cloned())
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
    let path = shell_path(&app.path);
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
    #[ignore = "read-only local Start Menu catalogue and one system icon; no launch or user windows"]
    fn native_start_catalogue_and_icon() {
        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        assert!(unsafe { CoInitializeEx(null(), 2) } >= 0);
        let _com = ComGuard;
        let apps = scan()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(!apps.is_empty(), "локальные ярлыки «Пуска» доступны");
        assert!(apps.len() <= 8192);
        assert!(apps.iter().all(|a| allowed(&a.path) && !a.name.is_empty()));
        assert!(apps.iter().take(16).any(|app| !Icon::load(app).0.is_null()));
    }

    #[test]
    fn personal_list_accepts_only_local_executable_paths() {
        assert!(parse_personal(r#"["C:\\Apps\\hello.exe","D:\\Links\\hello.lnk"]"#).is_ok());
        for text in [
            r#"["calc.exe"]"#,
            r#"["https://example.com/a.exe"]"#,
            r#"["\\\\server\\a.exe"]"#,
            r#"["//server/a.exe"]"#,
            r#"["\\\\?\\C:\\a.exe"]"#,
            r#"["C:\\a.cmd"]"#,
            "{}",
            "[42]",
        ] {
            assert!(parse_personal(text).is_err(), "{text}");
        }
    }
    #[test]
    fn shell_paths_normalize_separators_without_losing_unicode() {
        let encoded = shell_path(Path::new("C:\\Программы/Тест/app.lnk"));
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&encoded[..encoded.len() - 1]).unwrap(),
            "C:\\Программы\\Тест\\app.lnk"
        );
    }
    #[test]
    fn native_shell_struct_sizes() {
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<ShellExecuteInfo>(), 112);
            assert_eq!(size_of::<ShellFileInfo>(), 696);
        }
    }
}
