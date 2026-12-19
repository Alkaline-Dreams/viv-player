//! Notices when files in the library's folders change.
//!
//! Each folder has a thread waiting on Windows' `ReadDirectoryChangesW`. One
//! that can't be opened, say on a drive that isn't connected, is tried again
//! until it can.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// Wait until it has been quiet this long, so copying an album scans once.
const DEBOUNCE: Duration = Duration::from_millis(1500);
/// How long to wait before trying a folder again. Doubles each time.
const RETRY: Duration = Duration::from_secs(5);
#[cfg(windows)]
const RETRY_MAX: Duration = Duration::from_secs(120);

/// When something last changed, shared with the threads.
#[derive(Clone, Default)]
struct LastChange(Arc<Mutex<Option<Instant>>>);

impl LastChange {
    fn set(&self, at: Option<Instant>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }

    fn get(&self) -> Option<Instant> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct FolderWatcher {
    folders: Vec<PathBuf>,
    last_change: LastChange,
    retry: Duration,
    #[cfg(windows)]
    watches: Vec<windows_watch::Watch>,
}

impl Default for FolderWatcher {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            last_change: LastChange::default(),
            retry: RETRY,
            #[cfg(windows)]
            watches: Vec::new(),
        }
    }
}

impl FolderWatcher {
    /// Watch these folders from now on.
    pub(crate) fn sync(&mut self, folders: &[PathBuf]) {
        if self.folders == folders {
            return;
        }
        self.folders = folders.to_vec();
        #[cfg(windows)]
        {
            self.watches = folders
                .iter()
                .filter_map(|dir| {
                    windows_watch::Watch::start(dir.clone(), self.last_change.clone(), self.retry)
                })
                .collect();
        }
    }

    /// Forget changes so far, because a scan is about to find them.
    pub(crate) fn clear_pending(&self) {
        self.last_change.set(None);
    }

    /// True once after something changed and it has been quiet for a moment.
    pub(crate) fn take_due(&self) -> bool {
        let due = self
            .last_change
            .get()
            .is_some_and(|at| at.elapsed() >= DEBOUNCE);
        if due {
            self.clear_pending();
        }
        due
    }
}

#[cfg(windows)]
mod windows_watch {
    use std::{
        os::windows::ffi::OsStrExt,
        path::{Path, PathBuf},
        sync::Arc,
        time::{Duration, Instant},
    };

    use windows::{
        Win32::{
            Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
            Storage::FileSystem::{
                CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
                FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
                FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
                FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
            },
            System::{
                IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
                Threading::{
                    CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
                },
            },
        },
        core::PCWSTR,
    };

    use super::{LastChange, RETRY_MAX};

    /// A Windows handle that's closed when dropped.
    struct Handle(HANDLE);

    // SAFETY: events and files may be used and closed from any thread.
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}

    impl Handle {
        /// An event that stays set until it's reset.
        fn event() -> Option<Self> {
            // SAFETY: no pointers are passed.
            unsafe { CreateEventW(None, true, false, None) }
                .ok()
                .map(Self)
        }

        fn folder(dir: &Path) -> Option<Self> {
            let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: `wide` ends in a zero and outlives the call.
            unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    FILE_LIST_DIRECTORY.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    None,
                )
            }
            .ok()
            .map(Self)
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle is valid and nothing uses it after this.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// Watches one folder until dropped.
    pub(super) struct Watch {
        stop: Arc<Handle>,
    }

    impl Drop for Watch {
        /// Tells the thread to stop, but doesn't wait for it: it can be stuck
        /// for a while opening a folder on a network drive that's gone.
        fn drop(&mut self) {
            // SAFETY: the event is open for as long as `stop` exists.
            let _ = unsafe { SetEvent(self.stop.0) };
        }
    }

    impl Watch {
        pub(super) fn start(dir: PathBuf, change: LastChange, retry: Duration) -> Option<Self> {
            let stop = Arc::new(Handle::event()?);
            let watch = Self { stop: stop.clone() };
            std::thread::Builder::new()
                .name("folder-watcher".into())
                .spawn(move || run(&dir, &change, &stop, retry))
                .ok()?;
            Some(watch)
        }
    }

    fn run(dir: &Path, change: &LastChange, stop: &Handle, retry: Duration) {
        let mut wait = retry;
        // Set once changes may have been missed.
        let mut missed = false;
        loop {
            let started = Instant::now();
            if watch(dir, change, stop, missed) {
                return;
            }
            missed = true;
            if started.elapsed() > RETRY_MAX {
                wait = retry;
            }
            // SAFETY: `stop` is an open event.
            let waited = unsafe { WaitForSingleObject(stop.0, wait.as_millis() as u32) };
            if waited != WAIT_TIMEOUT {
                return;
            }
            wait = (wait * 2).min(RETRY_MAX);
        }
    }

    /// Report changes until told to stop, which returns true, or until the
    /// folder can't be watched any more.
    fn watch(dir: &Path, change: &LastChange, stop: &Handle, mut missed: bool) -> bool {
        let (Some(folder), Some(changed)) = (Handle::folder(dir), Handle::event()) else {
            return false;
        };
        // What changed isn't looked at, since a scan finds out anyway. Windows
        // wants the buffer aligned to 4 bytes.
        let mut buffer = vec![0_u32; 4 * 1024];
        loop {
            let mut pending = OVERLAPPED {
                hEvent: changed.0,
                ..Default::default()
            };
            // SAFETY: `buffer` and `pending` stay in place until the request is
            // done, which is waited for below on every path.
            let asked = unsafe {
                ReadDirectoryChangesW(
                    folder.0,
                    buffer.as_mut_ptr().cast(),
                    size_of_val(&buffer[..]) as u32,
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE
                        | FILE_NOTIFY_CHANGE_SIZE,
                    None,
                    Some(&raw mut pending),
                    None,
                )
            };
            if asked.is_err() {
                return false;
            }
            if std::mem::take(&mut missed) {
                change.set(Some(Instant::now()));
            }
            // SAFETY: both events are open. A request that was canceled still
            // has to end before its memory can go.
            let (woken, result) = unsafe {
                let woken = WaitForMultipleObjects(&[stop.0, changed.0], false, INFINITE);
                if woken.0 != WAIT_OBJECT_0.0 + 1 {
                    let _ = CancelIoEx(folder.0, Some(&raw const pending));
                }
                let mut read = 0;
                let result = GetOverlappedResult(folder.0, &raw const pending, &mut read, true);
                (woken, result)
            };
            if woken == WAIT_OBJECT_0 {
                return true;
            }
            if result.is_err() {
                return false;
            }
            change.set(Some(Instant::now()));
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Wait for a change to be reported, then forget it.
    fn reported(watcher: &FolderWatcher) -> bool {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            if watcher.last_change.get().is_some() {
                std::thread::sleep(Duration::from_millis(100));
                watcher.clear_pending();
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn keeps_watching_a_folder_that_comes_and_goes() {
        let root = std::env::temp_dir().join(format!("viv-watch-{}", std::process::id()));
        let dir = root.join("music");
        std::fs::create_dir_all(&root).unwrap();
        let mut watcher = FolderWatcher {
            retry: Duration::from_millis(20),
            ..Default::default()
        };
        watcher.sync(std::slice::from_ref(&dir));
        std::thread::sleep(Duration::from_millis(50));
        assert!(watcher.last_change.get().is_none(), "nothing there yet");

        for _ in 0..2 {
            std::fs::create_dir_all(dir.join("album")).unwrap();
            assert!(reported(&watcher), "the folder is back");
            std::fs::write(dir.join("album").join("a.mp3"), "x").unwrap();
            assert!(reported(&watcher), "a new song");
            std::fs::remove_dir_all(&dir).unwrap();
            assert!(reported(&watcher), "everything is gone");
        }

        std::fs::create_dir_all(&dir).unwrap();
        assert!(reported(&watcher));
        watcher.sync(&[]);
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(dir.join("b.mp3"), "x").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let after = watcher.last_change.get();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(after.is_none(), "no longer watched");
    }
}
