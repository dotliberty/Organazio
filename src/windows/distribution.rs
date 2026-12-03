use super::*;

// Distribution boundaries: setup, registry, graceful upgrade, and bounded HTTPS.

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, title: *const u16, kind: u32) -> i32;
    fn GetClassNameW(hwnd: Hwnd, text: *mut u16, capacity: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        path: *mut u16,
        size: *mut u32,
    ) -> i32;
}

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connection: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSetTimeouts(
        session: Handle,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpSetOption(session: Handle, option: u32, buffer: *const c_void, length: u32) -> i32;
    fn WinHttpSendRequest(
        request: Handle,
        headers: *const u16,
        length: u32,
        optional: Handle,
        optional_length: u32,
        total: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: Handle, reserved: Handle) -> i32;
    fn WinHttpQueryHeaders(
        request: Handle,
        info: u32,
        name: *const u16,
        buffer: Handle,
        length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(request: Handle, buffer: Handle, count: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}

struct HttpHandle(Handle);
impl Drop for HttpHandle {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns only WinHTTP handles, never kernel handles.
        unsafe {
            if !self.0.is_null() {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub fn http_get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let tail = url.strip_prefix("https://").ok_or("HTTPS is required")?;
    let (host, path) = tail.split_once('/').ok_or("Invalid HTTPS URL")?;
    if !["api.github.com", "github.com"].contains(&host)
        || path.contains(['\r', '\n', '\0', '\\', '#'])
    {
        return Err("Unexpected update host or URL".into());
    }
    // SAFETY: all strings are terminated; handles and buffers remain alive for
    // synchronous calls. TLS certificate validation is never disabled.
    unsafe {
        let session = HttpHandle(WinHttpOpen(
            wide(concat!("Organazio/", env!("CARGO_PKG_VERSION"))).as_ptr(),
            4,
            null(),
            null(),
            0,
        ));
        if session.0.is_null() {
            return Err(last_error("WinHTTP session"));
        }
        if WinHttpSetTimeouts(session.0, 10000, 10000, 15000, 15000) == 0 {
            return Err(last_error("WinHTTP timeouts"));
        }
        let connection = HttpHandle(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0));
        if connection.0.is_null() {
            return Err(last_error("WinHTTP connection"));
        }
        let request = HttpHandle(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            wide(&format!("/{path}")).as_ptr(),
            null(),
            null(),
            null(),
            0x00800000,
        ));
        if request.0.is_null() {
            return Err(last_error("WinHTTP request"));
        }
        let policy: u32 = 1; // Never redirect from HTTPS to HTTP.
        if WinHttpSetOption(request.0, 88, (&policy as *const u32).cast(), 4) == 0
            || WinHttpSendRequest(
                request.0,
                wide("Accept: application/vnd.github+json\r\n").as_ptr(),
                u32::MAX,
                null_mut(),
                0,
                0,
                0,
            ) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(last_error("HTTPS update request"));
        }
        let mut status = 0u32;
        let mut length = 4;
        if WinHttpQueryHeaders(
            request.0,
            19 | 0x20000000,
            null(),
            (&mut status as *mut u32).cast(),
            &mut length,
            null_mut(),
        ) == 0
            || status != 200
        {
            return Err(format!("GitHub returned HTTP {status}; try again later"));
        }
        let mut output = Vec::new();
        let mut buffer = [0u8; 16384];
        let started = Instant::now();
        loop {
            if started.elapsed().as_secs() > 120 {
                return Err("Update download exceeded its time limit".into());
            }
            let mut count = 0;
            if WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut count,
            ) == 0
            {
                return Err(last_error("HTTPS response read"));
            }
            if count == 0 {
                break;
            }
            if output.len() + count as usize > limit {
                return Err("Update response exceeds allowed size".into());
            }
            output.extend_from_slice(&buffer[..count as usize]);
        }
        Ok(output)
    }
}

pub fn distribution_message(text: &str, confirm: bool) -> bool {
    // SAFETY: modal native dialog owns no borrowed state beyond this call.
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide("Organazio").as_ptr(),
            if confirm { 0x24 } else { 0x40 },
        ) == 6
    }
}

fn registry_string(subkey: &str, name: &str) -> Result<Option<String>, String> {
    let mut buffer = vec![0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: predefined HKCU key and a bounded writable UTF-16 buffer.
    let code = unsafe {
        RegGetValueW(
            0x80000001u32 as i32 as isize as Handle,
            wide(subkey).as_ptr(),
            wide(name).as_ptr(),
            2,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code == 2 {
        return Ok(None);
    }
    if code != 0 {
        return Err(format!("Could not read installation settings: {code}"));
    }
    let end = buffer.iter().position(|&n| n == 0).unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end])
        .map(Some)
        .map_err(|e| e.to_string())
}

pub fn installed_options() -> Result<Option<crate::setup::Options>, String> {
    let Some(directory) = registry_string("Software\\Organazio", "InstallDir")? else {
        return Ok(None);
    };
    let directory = std::path::PathBuf::from(directory);
    crate::distribution::validate_directory(&directory)?;
    let mut startup = 0u32;
    let mut size = 4;
    // SAFETY: bounded DWORD output, only HKCU is read.
    let code = unsafe {
        RegGetValueW(
            0x80000001u32 as i32 as isize as Handle,
            wide("Software\\Organazio").as_ptr(),
            wide("Startup").as_ptr(),
            0x10,
            null_mut(),
            (&mut startup as *mut u32).cast(),
            &mut size,
        )
    };
    if code != 0 && code != 2 {
        return Err(format!("Could not read startup preference: {code}"));
    }
    Ok(Some(crate::setup::Options {
        directory,
        startup: startup != 0,
        launch: true,
    }))
}

const BROKER_CLASS: &str = "Organazio.DistributionControl.1";
const EXIT_REQUEST: u32 = 0x8000 + 42;
pub(super) struct DistributionBroker(Hwnd);

unsafe extern "system" fn broker_proc(hwnd: Hwnd, message: u32, w: usize, l: isize) -> isize {
    if message == EXIT_REQUEST {
        let id = BINDINGS
            .iter()
            .position(|b| b.2 == Action::Exit)
            .expect("Exit binding");
        // SAFETY: post the same normal Exit action as the registered shortcut.
        unsafe {
            PostThreadMessageW(THREAD.load(Ordering::Relaxed), WM_HOTKEY, id, 0);
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

impl DistributionBroker {
    pub(super) fn new() -> Result<Self, String> {
        let class = wide(BROKER_CLASS);
        let instance = register_ui_class(&class, broker_proc)?;
        // SAFETY: invisible tool window; never activates or participates in tiling.
        let hwnd = unsafe {
            CreateWindowExW(
                0x80,
                class.as_ptr(),
                wide("Organazio control").as_ptr(),
                0x80000000,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            Err(last_error("update control window"))
        } else {
            Ok(Self(hwnd))
        }
    }
}

impl Drop for DistributionBroker {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

pub fn prepare_install(directory: &std::path::Path) -> Result<(), String> {
    crate::distribution::validate_directory(directory)?;
    struct Search {
        expected: std::path::PathBuf,
        found: bool,
    }
    unsafe extern "system" fn visit(hwnd: Hwnd, data: isize) -> i32 {
        unsafe {
            let search = &mut *(data as *mut Search);
            let mut class = [0u16; 128];
            let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if length <= 0 || String::from_utf16_lossy(&class[..length as usize]) != BROKER_CLASS {
                return 1;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let process = OpenProcess(0x1000, 0, pid);
            if process.is_null() {
                return 1;
            }
            let mut path = vec![0u16; 32768];
            let mut length = path.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
            CloseHandle(process);
            if ok != 0
                && std::path::Path::new(&String::from_utf16_lossy(&path[..length as usize]))
                    == search.expected
            {
                search.found = true;
                PostMessageW(hwnd, EXIT_REQUEST, 0, 0);
            }
            1
        }
    }
    let mut search = Search {
        expected: directory.join("organazio.exe"),
        found: false,
    };
    // SAFETY: enumeration is synchronous; callback borrows the stack search only.
    unsafe {
        EnumWindows(visit, (&mut search as *mut Search) as isize);
    }
    let deadline =
        Instant::now() + std::time::Duration::from_secs(if search.found { 10 } else { 0 });
    loop {
        let mutex =
            unsafe { CreateMutexW(null(), 0, wide("Local\\Organazio.SingleInstance").as_ptr()) };
        if mutex.is_null() {
            return Err(last_error("installation process guard"));
        }
        let exists = unsafe { GetLastError() } == 183;
        unsafe {
            CloseHandle(mutex);
        }
        if !exists {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Закрой работающий Organazio через «Выход» и повтори установку. Принудительное завершение не выполнялось.".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
