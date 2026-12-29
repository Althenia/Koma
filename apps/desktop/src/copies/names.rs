use std::{os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification,
        FindFirstChangeNotificationW,
    },
    System::Threading::WaitForSingleObject,
};

/// One non-recursive notification per parent, not per book. Unlike an ordinary
/// file handle this must be closed with FindCloseChangeNotification.
pub(super) struct Changes(usize);

impl Changes {
    pub(super) fn watch(folder: &Path) -> Option<Self> {
        let mut path: Vec<_> = folder.as_os_str().encode_wide().collect();
        if !folder.is_absolute() || path.contains(&0) {
            return None;
        }
        path.push(0);
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME;
        // SAFETY: path is a live, NUL-terminated UTF-16 directory name.
        let handle = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 0, filter) };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        Some(Self(handle as usize))
    }

    pub(super) fn signaled(&self) -> bool {
        // SAFETY: the handle lives until drop. Never block the reader. On a
        // failed wait, recheck the folder and replace the unusable handle.
        unsafe { WaitForSingleObject(self.0 as HANDLE, 0) != WAIT_TIMEOUT }
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        // SAFETY: this object is the unique owner of a successful registration.
        unsafe { FindCloseChangeNotification(self.0 as HANDLE) };
    }
}
