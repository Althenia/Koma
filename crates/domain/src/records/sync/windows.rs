use super::*;
use std::{
    cell::{Cell, OnceCell},
    ffi::c_void,
    mem::{size_of, transmute},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, GENERIC_READ, HMODULE, INVALID_HANDLE_VALUE},
    Storage::{CloudFilters::*, FileSystem::*},
    System::{
        LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        SystemServices::{IO_REPARSE_TAG_CLOUD, IO_REPARSE_TAG_CLOUD_MASK},
    },
};

pub(super) struct Monitor {
    dll: OnceCell<HMODULE>,
    cloud: Cell<bool>,
}

type Hydrate =
    unsafe extern "system" fn(*mut c_void, i64, i64, CF_HYDRATE_FLAGS, *mut c_void) -> i32;

fn attributes(path: &Path) -> Option<(u32, u32)> {
    let mut file = WIN32_FIND_DATAW::default();
    let handle = unsafe { FindFirstFileW(wide(path).as_ptr(), &mut file) };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    unsafe {
        FindClose(handle);
    }
    Some((file.dwFileAttributes, file.dwReserved0))
}

fn cloud(attrs: u32, tag: u32) -> bool {
    attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0
        && tag & !IO_REPARSE_TAG_CLOUD_MASK == IO_REPARSE_TAG_CLOUD
}

fn checked_attributes(file: &fs::File) -> Result<(u32, u32), &'static str> {
    let message = "File changed. Refresh the folder.";
    let info = file.metadata().map_err(|_| message)?;
    if !info.is_file() || info.len() == 0 || info.len() > SNAPSHOT_LIMIT as u64 {
        return Err(message);
    }
    if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok((info.file_attributes(), 0));
    }
    let mut data = FILE_ATTRIBUTE_TAG_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut data).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
    {
        return Err(message);
    }
    Ok((data.FileAttributes, data.ReparseTag))
}

pub(super) fn open_local(path: &Path, delete: bool) -> Result<fs::File, &'static str> {
    let file = fs::OpenOptions::new()
        .access_mode(if delete {
            GENERIC_READ | DELETE
        } else {
            GENERIC_READ
        })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
        .open(path)
        .map_err(|_| "Cannot open snapshot. Check access and refresh.")?;
    let (attrs, tag) = checked_attributes(&file)?;
    let state = Monitor::new().classify(attrs, tag);
    if !state.ready() {
        return Err(state.description());
    }
    Ok(file)
}

pub(super) fn remove_reviewed(file: &fs::File) -> Result<(), &'static str> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err("Cannot delete snapshot. Refresh and check permissions.");
    }
    Ok(())
}

type RootInfo = unsafe extern "system" fn(
    *const u16,
    CF_SYNC_ROOT_INFO_CLASS,
    *mut c_void,
    u32,
    *mut u32,
) -> i32;
type PlaceholderState = unsafe extern "system" fn(u32, u32) -> CF_PLACEHOLDER_STATE;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

impl Monitor {
    pub(super) fn new() -> Self {
        Self {
            dll: OnceCell::new(),
            cloud: Cell::new(false),
        }
    }
    fn library(&self) -> HMODULE {
        *self.dll.get_or_init(|| unsafe {
            LoadLibraryExW(
                windows_sys::w!("cldapi.dll"),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        })
    }

    pub(super) fn provider(&self, path: &Path) -> SyncHealth {
        if !self.cloud.get()
            && !path
                .ancestors()
                .filter(|p| p.file_name().is_some())
                .any(|p| attributes(p).is_some_and(|(attrs, tag)| cloud(attrs, tag)))
        {
            return SyncHealth::Unknown;
        }
        if self.library().is_null() {
            return SyncHealth::Unreported;
        }
        let Some(address) =
            (unsafe { GetProcAddress(self.library(), windows_sys::s!("CfGetSyncRootInfoByPath")) })
        else {
            return SyncHealth::Unreported;
        };
        let info = unsafe { transmute::<unsafe extern "system" fn() -> isize, RootInfo>(address) };
        let mut result = CF_SYNC_ROOT_PROVIDER_INFO::default();
        let mut returned = 0;
        let size = size_of::<CF_SYNC_ROOT_PROVIDER_INFO>() as u32;
        let hr = unsafe {
            info(
                wide(path).as_ptr(),
                CF_SYNC_ROOT_INFO_PROVIDER,
                (&raw mut result).cast(),
                size,
                &mut returned,
            )
        };
        if hr < 0 || returned < size {
            return SyncHealth::Unreported;
        }
        match result.ProviderStatus {
            CF_PROVIDER_STATUS_DISCONNECTED | CF_PROVIDER_STATUS_TERMINATED => {
                SyncHealth::Disconnected
            }
            CF_PROVIDER_STATUS_ERROR => SyncHealth::Error,
            status if status & CF_PROVIDER_STATUS_CONNECTIVITY_LOST != 0 => SyncHealth::Offline,
            status
                if status
                    & (CF_PROVIDER_STATUS_POPULATE_CONTENT
                        | CF_PROVIDER_STATUS_POPULATE_NAMESPACE
                        | CF_PROVIDER_STATUS_POPULATE_METADATA
                        | CF_PROVIDER_STATUS_SYNC_INCREMENTAL)
                    != 0 =>
            {
                SyncHealth::Updating
            }
            CF_PROVIDER_STATUS_SYNC_FULL => SyncHealth::Synced,
            CF_PROVIDER_STATUS_IDLE => SyncHealth::Idle,
            _ => SyncHealth::Unreported,
        }
    }

    pub(super) fn download(&self, path: &Path) -> Result<(), &'static str> {
        let message = "Windows could not download this snapshot. Check the sync app and refresh.";
        let file = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(path)
            .map_err(|_| message)?;
        let (attrs, tag) = checked_attributes(&file)?;
        if self.classify(attrs, tag) != SnapshotState::OnlineOnly {
            return Err("Snapshot changed. Refresh before downloading.");
        }
        let Some(address) =
            (unsafe { GetProcAddress(self.library(), windows_sys::s!("CfHydratePlaceholder")) })
        else {
            return Err(message);
        };
        let hydrate =
            unsafe { transmute::<unsafe extern "system" fn() -> isize, Hydrate>(address) };
        let length = file.metadata().map_err(|_| message)?.len();
        if !(1..=SNAPSHOT_LIMIT as u64).contains(&length)
            || unsafe {
                hydrate(
                    file.as_raw_handle(),
                    0,
                    length as i64,
                    CF_HYDRATE_FLAG_NONE,
                    null_mut(),
                )
            } < 0
        {
            return Err(message);
        }
        Ok(())
    }

    pub(super) fn status(&self, path: &Path) -> SnapshotState {
        let Some((attrs, tag)) = attributes(path) else {
            return SnapshotState::Unavailable;
        };
        self.classify(attrs, tag)
    }

    fn classify(&self, attrs: u32, tag: u32) -> SnapshotState {
        let remote = attrs
            & (FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0;
        if !cloud(attrs, tag) {
            return if remote || attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                SnapshotState::Unavailable
            } else {
                SnapshotState::Local
            };
        }
        self.cloud.set(true);
        if self.library().is_null() {
            return SnapshotState::Unavailable;
        }
        let Some(address) = (unsafe {
            GetProcAddress(
                self.library(),
                windows_sys::s!("CfGetPlaceholderStateFromAttributeTag"),
            )
        }) else {
            return SnapshotState::Unavailable;
        };
        let status =
            unsafe { transmute::<unsafe extern "system" fn() -> isize, PlaceholderState>(address) };
        let flags = unsafe { status(attrs, tag) };
        if flags == CF_PLACEHOLDER_STATE_INVALID || flags & CF_PLACEHOLDER_STATE_PLACEHOLDER == 0 {
            SnapshotState::Unavailable
        } else if remote || flags & CF_PLACEHOLDER_STATE_PARTIALLY_ON_DISK != 0 {
            SnapshotState::OnlineOnly
        } else if flags & CF_PLACEHOLDER_STATE_PARTIAL != 0
            || flags & CF_PLACEHOLDER_STATE_IN_SYNC == 0
        {
            SnapshotState::Pending
        } else {
            SnapshotState::Synced
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(&dll) = self.dll.get()
            && !dll.is_null()
        {
            unsafe {
                FreeLibrary(dll);
            }
        }
    }
}
