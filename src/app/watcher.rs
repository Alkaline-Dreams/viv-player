//! Live filesystem watcher for library folders.
//!
//! Uses Windows `ReadDirectoryChangesW` with overlapped I/O and a manual-reset
//! stop event so watcher threads exit immediately when folders change or the
//! app closes, with zero external crate dependencies.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Wait this long after the last filesystem event before triggering a rescan so
/// copying an entire album only scans once.
const DEBOUNCE: Duration = Duration::from_millis(1500);

/// Watches a set of library folders and reports when a debounced rescan is due.
pub(crate) struct FolderWatcher {
    folders: Vec<PathBuf>,
    last_event: Arc<Mutex<Option<Instant>>>,
    #[cfg(windows)]
    handles: Vec<WatchThread>,
}

impl Default for FolderWatcher {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            last_event: Arc::new(Mutex::new(None)),
            #[cfg(windows)]
            handles: Vec::new(),
        }
    }
}

impl FolderWatcher {
    /// Update the watched folder set; no-op when the list hasn't changed.
    pub(crate) fn sync(&mut self, folders: &[PathBuf]) {
        if self.folders == folders {
            return;
        }
        self.folders = folders.to_vec();
        #[cfg(windows)]
        {
            self.handles.clear();
            for folder in &self.folders {
                if let Some(handle) = WatchThread::spawn(folder.clone(), self.last_event.clone()) {
                    self.handles.push(handle);
                }
            }
        }
    }

    /// Clear any pending event (e.g. after our own tag editor writes a file).
    pub(crate) fn clear_pending(&self) {
        if let Ok(mut guard) = self.last_event.lock() {
            *guard = None;
        }
    }

    /// Returns `true` once a filesystem change has been quiet for [`DEBOUNCE`].
    pub(crate) fn take_due(&self) -> bool {
        let Ok(mut guard) = self.last_event.lock() else {
            return false;
        };
        if let Some(at) = *guard
            && at.elapsed() >= DEBOUNCE
        {
            *guard = None;
            return true;
        }
        false
    }
}

#[cfg(windows)]
struct WatchThread {
    stop_flag: Arc<AtomicBool>,
    stop_event: usize,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl Drop for WatchThread {
    fn drop(&mut self) {
        use windows::Win32::{
            Foundation::{CloseHandle, HANDLE},
            System::Threading::SetEvent,
        };
        self.stop_flag.store(true, Ordering::Release);
        let ev = HANDLE(self.stop_event as *mut core::ffi::c_void);
        // SAFETY: `ev` is a valid manual-reset event handle owned by this WatchThread.
        unsafe {
            let _ = SetEvent(ev);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        unsafe {
            let _ = CloseHandle(ev);
        }
    }
}

#[cfg(windows)]
impl WatchThread {
    fn spawn(folder: PathBuf, last_event: Arc<Mutex<Option<Instant>>>) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::{
            Foundation::{CloseHandle, ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0},
            Storage::FileSystem::{
                CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
                FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
                FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
                FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
            },
            System::{
                IO::{CancelIo, GetOverlappedResult, OVERLAPPED},
                Threading::{CreateEventW, INFINITE, ResetEvent, WaitForMultipleObjects},
            },
        };
        use windows::core::PCWSTR;

        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let stop_raw = stop_event.0 as usize;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let flag_clone = stop_flag.clone();

        let join = std::thread::Builder::new()
            .name("folder-watcher".into())
            .spawn(move || {
                let wide: Vec<u16> = folder
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let dir = unsafe {
                    CreateFileW(
                        PCWSTR(wide.as_ptr()),
                        FILE_LIST_DIRECTORY.0,
                        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                        None,
                        OPEN_EXISTING,
                        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                        None,
                    )
                };
                let Ok(dir) = dir else {
                    return;
                };
                let Ok(io_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
                    unsafe {
                        let _ = CloseHandle(dir);
                    }
                    return;
                };
                let stop_h = HANDLE(stop_raw as *mut core::ffi::c_void);
                let mut buf = vec![0u8; 16 * 1024];
                let flags = FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE;

                while !flag_clone.load(Ordering::Acquire) {
                    unsafe {
                        let _ = ResetEvent(io_event);
                    }
                    let mut overlapped = OVERLAPPED {
                        hEvent: io_event,
                        ..Default::default()
                    };
                    let mut bytes_returned = 0u32;
                    let ok = unsafe {
                        ReadDirectoryChangesW(
                            dir,
                            buf.as_mut_ptr().cast(),
                            buf.len() as u32,
                            true,
                            flags,
                            Some(&mut bytes_returned),
                            Some(&mut overlapped),
                            None,
                        )
                    };
                    if let Err(err) = ok
                        && err.code() != ERROR_IO_PENDING.to_hresult()
                    {
                        break;
                    }
                    let handles = [stop_h, io_event];
                    let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                    if wait == WAIT_OBJECT_0 {
                        unsafe {
                            let _ = CancelIo(dir);
                        }
                        break;
                    }
                    if wait.0 == WAIT_OBJECT_0.0 + 1 {
                        let mut transferred = 0u32;
                        let done = unsafe {
                            GetOverlappedResult(dir, &overlapped, &mut transferred, false)
                        };
                        if done.is_err() {
                            break;
                        }
                        if let Ok(mut guard) = last_event.lock() {
                            *guard = Some(Instant::now());
                        }
                    } else {
                        break;
                    }
                }
                unsafe {
                    let _ = CloseHandle(io_event);
                    let _ = CloseHandle(dir);
                }
            })
            .ok()?;

        Some(Self {
            stop_flag,
            stop_event: stop_raw,
            join: Some(join),
        })
    }
}
