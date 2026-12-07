use super::{wide, MAP_CLASS, MAP_TITLE};
use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
    System::Threading::{CreateMutexExW, SYNCHRONIZATION_SYNCHRONIZE},
    UI::WindowsAndMessaging::FindWindowW,
};

pub(super) fn acquire() -> io::Result<Option<OwnedHandle>> {
    let Some(guard) = create_once(r"Local\com.dia4tools.hellworm.Overlay")? else {
        return Ok(None);
    };
    // Older releases have a map window but did not create the session mutex.
    let previous = unsafe { FindWindowW(wide(MAP_CLASS).as_ptr(), wide(MAP_TITLE).as_ptr()) };
    Ok(previous.is_null().then_some(guard))
}

fn create_once(name: &str) -> io::Result<Option<OwnedHandle>> {
    let name = wide(name);
    unsafe {
        let handle = CreateMutexExW(null(), name.as_ptr(), 0, SYNCHRONIZATION_SYNCHRONIZE);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
        let guard = OwnedHandle::from_raw_handle(handle);
        Ok((!already_running).then_some(guard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_launches_leave_the_first_guard_in_place_until_exit() {
        let name = format!(r"Local\com.dia4tools.hellworm.test.{}", std::process::id());
        let first = create_once(&name).unwrap().unwrap();
        assert!(create_once(&name).unwrap().is_none());
        assert!(create_once(&name).unwrap().is_none());
        drop(first);
        assert!(create_once(&name).unwrap().is_some());
    }
}
