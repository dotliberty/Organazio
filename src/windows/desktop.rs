//! Read-only запасной GUID стола, когда foreground принадлежит оболочке или отсутствует.
use super::*;

#[link(name = "user32")]
extern "system" {
    fn GetClassNameW(hwnd: Hwnd, name: *mut u16, count: i32) -> i32;
}

pub(super) fn shell_surface(hwnd: Hwnd) -> Option<bool> {
    let mut name = [0u16; 128];
    let count = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    if count <= 0 {
        return None;
    }
    let name = String::from_utf16_lossy(&name[..count as usize]);
    Some(matches!(
        name.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "tooltips_class32"
            | "#32768"
    ))
}

#[link(name = "kernel32")]
extern "system" {
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
}

fn read_hint(path: &str) -> Option<Guid> {
    let mut id = Guid::default();
    let mut size = size_of::<Guid>() as u32;
    let mut kind = 0;
    // SAFETY: читается только бинарный GUID, буфер ограничен размером структуры.
    let status = unsafe {
        RegGetValueW(
            0x80000001u32 as i32 as isize as Handle,
            wide(path).as_ptr(),
            wide("CurrentVirtualDesktop").as_ptr(),
            8,
            &mut kind,
            (&mut id as *mut Guid).cast(),
            &mut size,
        )
    };
    (status == 0 && kind == 3 && size == 16 && id != Guid::default()).then_some(id)
}

pub(super) fn current_hint() -> Option<Guid> {
    const BASE: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer";
    read_hint(&format!(r"{BASE}\VirtualDesktops")).or_else(|| {
        let mut session = 0;
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
            return None;
        }
        read_hint(&format!(r"{BASE}\SessionInfo\{session}\VirtualDesktops"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "read-only Explorer current desktop GUID; requires a running Windows shell"]
    fn native_desktop_hint_without_foreground_window() {
        assert!(current_hint().is_some());
        assert!(read_hint(r"Software\Organazio\NoSuchDesktopHint").is_none());
    }
}
