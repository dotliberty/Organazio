//! Проверка границы прав без попыток повысить привилегии.
use super::{Handle, WindowId};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AccessError {
    Windows(u32),
    InvalidToken,
    StaleWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WindowAccess {
    Manageable,
    HigherIntegrity,
    Unknown(AccessError),
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn IsValidSid(sid: *const c_void) -> i32;
    fn GetLengthSid(sid: *const c_void) -> u32;
    fn GetSidSubAuthorityCount(sid: *const c_void) -> *const u8;
    fn GetSidSubAuthority(sid: *const c_void, index: u32) -> *const u32;
}

struct OwnedHandle(Handle);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: дескриптор принадлежит этой обёртке и закрывается ровно один раз.
        unsafe { super::CloseHandle(self.0) };
    }
}

fn last_error() -> AccessError {
    // SAFETY: чтение ошибки немедленно после неуспешного вызова.
    AccessError::Windows(unsafe { super::GetLastError() })
}

#[repr(C)]
struct Label {
    sid: *const c_void,
    attributes: u32,
}

pub(super) fn process_integrity(pid: u32) -> Result<u32, AccessError> {
    // SAFETY: используются только права чтения; все выходные буферы принадлежат нам.
    unsafe {
        let process = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if process.is_null() {
            return Err(last_error());
        }
        let process = OwnedHandle(process);
        let mut token = null_mut();
        if OpenProcessToken(process.0, 8, &mut token) == 0 {
            return Err(last_error());
        }
        let token = OwnedHandle(token);
        let mut required = 0;
        if GetTokenInformation(token.0, 25, null_mut(), 0, &mut required) != 0
            || super::GetLastError() != 122 // ERROR_INSUFFICIENT_BUFFER
            || required < size_of::<Label>() as u32
            || required > 65536
        {
            return Err(AccessError::InvalidToken);
        }
        // Выравнивание достаточно для TOKEN_MANDATORY_LABEL и вложенного SID.
        let mut buffer = vec![0usize; (required as usize).div_ceil(size_of::<usize>())];
        let capacity = buffer.len() * size_of::<usize>();
        let mut returned = 0;
        if GetTokenInformation(
            token.0,
            25,
            buffer.as_mut_ptr().cast(),
            required,
            &mut returned,
        ) == 0
        {
            return Err(last_error());
        }
        if returned < size_of::<Label>() as u32 || returned as usize > capacity {
            return Err(AccessError::InvalidToken);
        }
        let label = &*buffer.as_ptr().cast::<Label>();
        let start = buffer.as_ptr() as usize;
        let end = start + returned as usize;
        let sid = label.sid as usize;
        // Сначала проверяется минимальный заголовок SID, затем его полная длина.
        if sid < start || sid > end.saturating_sub(8) {
            return Err(AccessError::InvalidToken);
        }
        let count = *GetSidSubAuthorityCount(label.sid);
        let sid_size = 8 + usize::from(count) * 4;
        if count == 0
            || sid_size > end - sid
            || IsValidSid(label.sid) == 0
            || GetLengthSid(label.sid) as usize != sid_size
        {
            return Err(AccessError::InvalidToken);
        }
        Ok(*GetSidSubAuthority(label.sid, u32::from(count - 1)))
    }
}

pub(super) fn own_integrity() -> Result<u32, AccessError> {
    // SAFETY: идентификатор текущего процесса не требует дескриптора.
    process_integrity(unsafe { super::GetCurrentProcessId() })
}

pub(super) fn compare(
    own: Result<u32, AccessError>,
    target: Result<u32, AccessError>,
) -> WindowAccess {
    match (own, target) {
        (Ok(own), Ok(target)) if target > own => WindowAccess::HigherIntegrity,
        (Ok(_), Ok(_)) => WindowAccess::Manageable,
        (Err(error), _) | (_, Err(error)) => WindowAccess::Unknown(error),
    }
}

fn classify_with(
    id: WindowId,
    own: Result<u32, AccessError>,
    target: impl FnOnce() -> Result<u32, AccessError>,
) -> WindowAccess {
    if !id.live() {
        return WindowAccess::Unknown(AccessError::StaleWindow);
    }
    let result = compare(own, target());
    if id.live() {
        result
    } else {
        WindowAccess::Unknown(AccessError::StaleWindow)
    }
}

/// Только один шаг: PID-кэш никогда не хранится в State или ResizeSession.
pub(super) struct FrameAccess {
    own: Result<u32, AccessError>,
    processes: BTreeMap<u32, Result<u32, AccessError>>,
    queries: u64,
}

impl FrameAccess {
    pub(super) fn new() -> Self {
        let own = own_integrity();
        let mut processes = BTreeMap::new();
        // SAFETY: чтение идентификатора нашего процесса.
        processes.insert(unsafe { super::GetCurrentProcessId() }, own);
        Self {
            own,
            processes,
            queries: 1,
        }
    }

    fn integrity(&mut self, pid: u32) -> Result<u32, AccessError> {
        *self.processes.entry(pid).or_insert_with(|| {
            self.queries += 1;
            process_integrity(pid)
        })
    }

    pub(super) fn classify(&mut self, id: WindowId) -> WindowAccess {
        classify_with(id, self.own, || self.integrity(id.pid))
    }

    pub(super) fn can_manage(&mut self, id: WindowId) -> bool {
        self.classify(id) == WindowAccess::Manageable
    }

    pub(super) fn queries(&self) -> u64 {
        self.queries
    }
}

pub(super) fn can_manage(id: WindowId) -> bool {
    classify_with(id, own_integrity(), || process_integrity(id.pid)) == WindowAccess::Manageable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_queries_are_shared_only_inside_one_frame_including_failures() {
        let pid = unsafe { super::super::GetCurrentProcessId() };
        let mut first = FrameAccess::new();
        for _ in 0..30 {
            assert!(first.integrity(pid).is_ok());
        }
        assert_eq!(first.queries(), 1);
        for _ in 0..30 {
            assert!(first.integrity(0).is_err());
        }
        assert_eq!(first.queries(), 2);
        assert!(!first.can_manage(WindowId { hwnd: 0, pid }));
        assert_eq!(first.queries(), 2);
        let mut next = FrameAccess::new();
        assert_eq!(next.queries(), 1);
        assert!(next.integrity(0).is_err());
        assert_eq!(next.queries(), 2);
    }

    #[test]
    fn integrity_comparison_does_not_guess_when_queries_fail() {
        assert_eq!(compare(Ok(0x2000), Ok(0x1000)), WindowAccess::Manageable);
        assert_eq!(compare(Ok(0x2000), Ok(0x2000)), WindowAccess::Manageable);
        assert_eq!(
            compare(Ok(0x2000), Ok(0x3000)),
            WindowAccess::HigherIntegrity
        );
        let error = AccessError::Windows(5);
        assert_eq!(
            compare(Ok(0x2000), Err(error)),
            WindowAccess::Unknown(error)
        );
        assert_eq!(
            compare(Err(error), Ok(0x3000)),
            WindowAccess::Unknown(error)
        );
    }

    #[test]
    fn own_token_is_readable_and_invalid_process_is_not_assumed_manageable() {
        assert!(own_integrity().is_ok());
        assert!(process_integrity(0).is_err());
        assert!(!can_manage(WindowId { hwnd: 0, pid: 0 }));
    }
}
