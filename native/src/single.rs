//! Keeps the program to one window: two would fight over the nick and the files.

use std::fs::{File, TryLockError};
use std::path::Path;

/// Returns None when the program already runs. The system frees the lock when the program ends, however that happens.
pub fn only_one(dir: &Path) -> Option<Option<File>> {
    let _ = std::fs::create_dir_all(dir);
    let file = File::options().write(true).create(true).truncate(false).open(dir.join("running.lock"));
    match file.map(|file| (file.try_lock(), file)) {
        Ok((Err(TryLockError::WouldBlock), _)) => None,
        Ok((Ok(()), file)) => Some(Some(file)),
        // A folder without locks is no reason not to start.
        _ => Some(None),
    }
}

/// Brings the window that is already open to the front.
#[cfg(windows)]
pub fn show_other(title: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> isize;
        fn IsIconic(window: isize) -> i32;
        fn ShowWindow(window: isize, how: i32) -> i32;
        fn SetForegroundWindow(window: isize) -> i32;
    }
    const RESTORE: i32 = 9;
    // Of winit. The window of the Tauri client has the same title, but another class.
    let class: Vec<u16> = "Window Class".encode_utf16().chain([0]).collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // SAFETY: both texts end with a zero and live longer than the call; a window that is gone is only an error.
    unsafe {
        let window = FindWindowW(class.as_ptr(), title.as_ptr());
        if window != 0 {
            if IsIconic(window) != 0 {
                ShowWindow(window, RESTORE);
            }
            SetForegroundWindow(window);
        }
    }
}

/// shortcut: on Linux the open window stays where it is, use D-Bus activation when somebody misses it.
#[cfg(not(windows))]
pub fn show_other(_: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_one_waits_until_the_first_is_gone() {
        let dir = std::env::temp_dir().join(format!("luna-single-{}", crate::servers::new_id()));
        let first = only_one(&dir);
        assert!(first.as_ref().is_some_and(Option::is_some));
        assert!(only_one(&dir).is_none());
        drop(first);
        assert!(only_one(&dir).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
