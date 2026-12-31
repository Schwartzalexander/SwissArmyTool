//! Background, non-recursive ICA monitoring. No GUI or power work on this thread.
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, SystemTime},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub folders: Vec<PathBuf>,
    pub max_age_seconds: u32,
    pub delete_old: bool,
    pub delete_age_seconds: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            folders: vec![],
            max_age_seconds: 60,
            delete_old: false,
            delete_age_seconds: 3600,
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    Folder(PathBuf, String),
    Open(PathBuf, String),
    Delete(PathBuf, String),
}

pub struct Worker {
    tx: Sender<(u64, Option<Settings>)>,
    generation: Arc<AtomicU64>,
    pub errors: Receiver<Failure>,
}

impl Worker {
    pub fn start(settings: Settings) -> Self {
        let (tx, rx) = mpsc::channel::<(u64, Option<Settings>)>();
        let (errors_tx, errors) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let current_generation = generation.clone();
        thread::Builder::new()
            .name("ICA Watcher".into())
            .spawn(move || {
                use windows_sys::Win32::System::Com::*;
                unsafe {
                    CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED as u32);
                }
                struct Com;
                impl Drop for Com {
                    fn drop(&mut self) {
                        unsafe {
                            CoUninitialize();
                        }
                    }
                }
                let _com = Com;
                let mut settings = settings;
                let mut scanner = Scanner::default();
                let mut generation = 0;
                loop {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok((revision, Some(next))) => {
                            generation = revision;
                            // Keep history on age/cleanup changes; baseline new folders and re-enabling.
                            if settings.enabled != next.enabled {
                                scanner = Scanner::default();
                            }
                            settings = next;
                            while let Ok((revision, next)) = rx.try_recv() {
                                generation = revision;
                                match next {
                                    Some(next) => {
                                        if settings.enabled != next.enabled {
                                            scanner = Scanner::default();
                                        }
                                        settings = next;
                                    }
                                    None => return,
                                }
                            }
                        }
                        Ok((_, None)) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    if settings.enabled {
                        scanner.scan_until(
                            &settings,
                            SystemTime::now(),
                            open_file,
                            |error| {
                                let _ = errors_tx.send(error);
                            },
                            || current_generation.load(Ordering::Acquire) == generation,
                        );
                    }
                }
            })
            .expect("cannot start ICA Watcher");
        Self {
            tx,
            errors,
            generation,
        }
    }

    pub fn update(&self, settings: &Settings) {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send((generation, Some(settings.clone())));
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send((generation, None));
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    created: SystemTime,
}

struct Seen {
    stamp: Stamp,
    handled: bool,
    reported: bool,
    opened_at: Option<SystemTime>,
}

#[derive(Default)]
struct Folder {
    initialized: bool,
    files: HashMap<PathBuf, Seen>,
}

#[derive(Default)]
struct Scanner {
    folders: HashMap<PathBuf, Folder>,
    reported: HashSet<PathBuf>,
}

fn age(now: SystemTime, time: SystemTime) -> Duration {
    now.duration_since(time).unwrap_or_default()
}

fn is_ica(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ica"))
}

impl Scanner {
    #[cfg(test)]
    fn scan(
        &mut self,
        settings: &Settings,
        now: SystemTime,
        open: impl FnMut(&Path) -> Result<(), String>,
        report: impl FnMut(Failure),
    ) {
        self.scan_until(settings, now, open, report, || true);
    }
    fn scan_until(
        &mut self,
        settings: &Settings,
        now: SystemTime,
        mut open: impl FnMut(&Path) -> Result<(), String>,
        mut report: impl FnMut(Failure),
        current: impl Fn() -> bool,
    ) {
        if !settings.enabled {
            return;
        }
        self.folders
            .retain(|path, _| settings.folders.contains(path));
        self.reported.retain(|path| settings.folders.contains(path));
        for path in &settings.folders {
            if !current() {
                return;
            }
            let entries = match fs::read_dir(path) {
                Ok(entries) => {
                    self.reported.remove(path);
                    entries
                }
                Err(error) => {
                    if self.reported.insert(path.clone()) {
                        report(Failure::Folder(path.clone(), error.to_string()));
                    }
                    continue;
                }
            };
            let folder = self.folders.entry(path.clone()).or_default();
            let mut present = HashSet::new();
            let mut complete = true;
            for entry in entries {
                if !current() {
                    return;
                }
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(_) => {
                        complete = false;
                        continue;
                    }
                };
                let file = entry.path();
                if !is_ica(&file) {
                    continue;
                }
                // Never follow symlinks/reparse points to delete a target outside this folder.
                let metadata = match fs::symlink_metadata(&file) {
                    Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => meta,
                    _ => continue,
                };
                present.insert(file.clone());
                let modified = metadata.modified().unwrap_or(now);
                let stamp = Stamp {
                    size: metadata.len(),
                    modified,
                    created: metadata.created().unwrap_or(modified),
                };
                let observed_before = folder.files.contains_key(&file);
                let seen = folder.files.entry(file.clone()).or_insert_with(|| Seen {
                    stamp: stamp.clone(),
                    handled: !folder.initialized,
                    reported: false,
                    opened_at: None,
                });
                // Replacements at the same path count as new, ordinary edits do not reopen a launched file.
                if seen.stamp.created != stamp.created {
                    seen.handled = false;
                    seen.reported = false;
                    seen.opened_at = None;
                }
                let stable = observed_before
                    && seen.stamp == stamp
                    && age(now, modified) >= Duration::from_secs(1);
                seen.stamp = stamp.clone();
                if !stable {
                    continue;
                }
                let file_age = age(now, stamp.created);
                if !seen.handled {
                    if age(now, modified) > Duration::from_secs(settings.max_age_seconds.into()) {
                        seen.handled = true;
                    } else if stamp.size > 0 {
                        if !current() {
                            return;
                        }
                        match open(&file) {
                            Ok(()) => {
                                seen.handled = true;
                                seen.reported = false;
                                seen.opened_at = Some(now);
                            }
                            Err(error) => {
                                if !seen.reported {
                                    report(Failure::Open(file.clone(), error));
                                    seen.reported = true;
                                }
                            }
                        }
                    }
                }
                // Cleanup only when both creation and modification are old enough.
                // An eligible launch gets priority over cleanup during the same scan.
                if settings.delete_old
                    && seen.handled
                    && seen
                        .opened_at
                        .is_none_or(|opened| age(now, opened) >= Duration::from_secs(5))
                    && file_age >= Duration::from_secs(settings.delete_age_seconds.into())
                    && age(now, modified) >= Duration::from_secs(settings.delete_age_seconds.into())
                {
                    if !current() {
                        return;
                    }
                    if let Err(error) = fs::remove_file(&file)
                        && !seen.reported
                    {
                        report(Failure::Delete(file.clone(), error.to_string()));
                        seen.reported = true;
                    }
                }
            }
            if complete {
                folder.files.retain(|file, _| present.contains(file));
                folder.initialized = true;
            }
        }
    }
}

fn open_file(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    // Deny concurrent writers while dispatching the completed download to Windows.
    // Sharing violation is retried by the next scan (within the maximum age).
    let _guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|e| e.to_string())?;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW: {result}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join("opencode").join(format!(
                "sat-ica-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, "[WFClient]\n").unwrap();
            path
        }
        fn settings(&self) -> Settings {
            Settings {
                enabled: true,
                folders: vec![self.0.clone()],
                ..Settings::default()
            }
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn only_new_stable_ica_files_open_once() {
        let temp = Temp::new();
        temp.file("existing.ica");
        let settings = temp.settings();
        let mut scanner = Scanner::default();
        let now = SystemTime::now() + Duration::from_secs(2);
        scanner.scan(
            &settings,
            now,
            |_| panic!("baseline opened"),
            |_| panic!("unexpected error"),
        );
        let new = temp.file("new.ICA");
        temp.file("ignore.txt");
        fs::create_dir(temp.0.join("nested")).unwrap();
        fs::write(temp.0.join("nested/ignore.ica"), "nested").unwrap();
        let mut opened = vec![];
        for _ in 0..3 {
            scanner.scan(
                &settings,
                now,
                |p| {
                    opened.push(p.to_owned());
                    Ok(())
                },
                |_| panic!("unexpected error"),
            );
        }
        assert_eq!(opened.len(), 1);
        assert!(
            opened[0]
                .to_string_lossy()
                .eq_ignore_ascii_case(&new.to_string_lossy())
        );
    }
    #[test]
    fn stale_files_are_not_opened_and_cleanup_is_opt_in() {
        let temp = Temp::new();
        let mut settings = temp.settings();
        let mut scanner = Scanner::default();
        scanner.scan(&settings, SystemTime::now(), |_| Ok(()), |_| {});
        let stale = temp.file("stale.ica");
        let now = SystemTime::now() + Duration::from_secs(7200);
        scanner.scan(&settings, now, |_| panic!("old file opened"), |_| {});
        assert!(stale.exists());
        settings.delete_old = true;
        scanner.scan(&settings, now, |_| panic!("old file opened"), |_| {});
        assert!(!stale.exists());
    }
    #[test]
    fn disabled_and_removed_folders_are_ignored_and_errors_retry() {
        let temp = Temp::new();
        let mut settings = temp.settings();
        let mut scanner = Scanner::default();
        scanner.scan(&settings, SystemTime::now(), |_| Ok(()), |_| {});
        temp.file("new.ica");
        let now = SystemTime::now() + Duration::from_secs(2);
        let mut errors = 0;
        for _ in 0..3 {
            scanner.scan(
                &settings,
                now,
                |_| Err("no association".into()),
                |_| errors += 1,
            );
        }
        assert_eq!(errors, 1);
        let mut opened = 0;
        scanner.scan(
            &settings,
            now,
            |_| {
                opened += 1;
                Ok(())
            },
            |_| {},
        );
        assert_eq!(opened, 1);
        settings.enabled = false;
        temp.file("disabled.ica");
        scanner.scan(&settings, now, |_| panic!("disabled opened"), |_| {});
        settings.enabled = true;
        settings.folders.clear();
        scanner.scan(&settings, now, |_| panic!("removed folder opened"), |_| {});
    }
    #[test]
    fn writing_empty_and_unrelated_files_are_not_opened_or_deleted() {
        let temp = Temp::new();
        let mut settings = temp.settings();
        let mut scanner = Scanner::default();
        scanner.scan(&settings, SystemTime::now(), |_| Ok(()), |_| {});
        let path = temp.file("download.ica");
        scanner.scan(
            &settings,
            SystemTime::now(),
            |_| panic!("unfinished opened"),
            |_| {},
        );
        fs::write(&path, "").unwrap();
        scanner.scan(
            &settings,
            SystemTime::now() + Duration::from_secs(2),
            |_| panic!("empty opened"),
            |_| {},
        );
        assert!(path.exists());
        let text = temp.file("keep.txt");
        settings.delete_old = true;
        scanner.scan(
            &settings,
            SystemTime::now() + Duration::from_secs(7200),
            |_| panic!("stale opened"),
            |_| {},
        );
        assert!(text.exists());
    }
    #[test]
    fn changes_must_settle_and_age_limit_is_inclusive() {
        let temp = Temp::new();
        let mut settings = temp.settings();
        settings.max_age_seconds = 3;
        let mut scanner = Scanner::default();
        scanner.scan(&settings, SystemTime::now(), |_| Ok(()), |_| {});
        let path = temp.file("still-writing.ica");
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let now = modified + Duration::from_secs(3);
        scanner.scan(
            &settings,
            now,
            |_| panic!("first observation opened"),
            |_| {},
        );
        fs::write(&path, "changed size while downloading").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        scanner.scan(&settings, now, |_| panic!("changing file opened"), |_| {});
        let mut opened = 0;
        scanner.scan(
            &settings,
            now,
            |_| {
                opened += 1;
                Ok(())
            },
            |_| {},
        );
        assert_eq!(
            opened, 1,
            "a file exactly at the age limit must be eligible"
        );
    }
    #[test]
    fn recently_launched_files_get_cleanup_grace_and_cancellation_stops_scan() {
        let temp = Temp::new();
        let mut settings = temp.settings();
        settings.delete_old = true;
        settings.delete_age_seconds = 1;
        let mut scanner = Scanner::default();
        scanner.scan(&settings, SystemTime::now(), |_| Ok(()), |_| {});
        let path = temp.file("new.ica");
        let now = SystemTime::now() + Duration::from_secs(2);
        scanner.scan(&settings, now, |_| Ok(()), |_| {});
        let mut opened = 0;
        scanner.scan(
            &settings,
            now,
            |_| {
                opened += 1;
                Ok(())
            },
            |_| {},
        );
        assert_eq!(opened, 1);
        assert!(
            path.exists(),
            "must not delete before the handler can read the file"
        );
        scanner.scan_until(
            &settings,
            now + Duration::from_secs(10),
            |_| panic!("reopened"),
            |_| {},
            || false,
        );
        assert!(path.exists(), "a cancelled scan must not delete");
        scanner.scan(
            &settings,
            now + Duration::from_secs(10),
            |_| panic!("reopened"),
            |_| {},
        );
        assert!(!path.exists());
    }
    #[test]
    fn missing_folder_errors_are_reported_once_and_recovery_baselines_existing_files() {
        let temp = Temp::new();
        let folder = temp.0.join("not available yet");
        let settings = Settings {
            enabled: true,
            folders: vec![folder.clone()],
            ..Settings::default()
        };
        let mut scanner = Scanner::default();
        let mut errors = 0;
        for _ in 0..3 {
            scanner.scan(
                &settings,
                SystemTime::now(),
                |_| panic!("missing folder opened"),
                |_| errors += 1,
            );
        }
        assert_eq!(errors, 1);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("existing.ica"), "existing").unwrap();
        let now = SystemTime::now() + Duration::from_secs(2);
        for _ in 0..2 {
            scanner.scan(
                &settings,
                now,
                |_| panic!("baseline after recovery opened"),
                |_| panic!("recovery error"),
            );
        }
    }
    #[test]
    fn launcher_rejects_files_that_still_have_a_writer() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = Temp::new();
        let path = temp.file("locked-download.ica");
        let _writer = fs::OpenOptions::new()
            .write(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert!(
            open_file(&path).is_err(),
            "must not dispatch a partially written download"
        );
    }
}
