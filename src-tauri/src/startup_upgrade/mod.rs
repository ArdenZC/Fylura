//! A native modal loop remains live while SQLite opens on a worker. No webview,
//! IPC permission, indexer or watcher is started before the database is ready.
use fylura_tauri::db::Database;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};
#[cfg(target_os = "macos")]
mod macos;
#[cfg(feature = "native-qa")]
mod qa;
#[cfg(windows)]
mod windows;

#[cfg(feature = "native-qa")]
pub fn run_native_qa() -> Result<(), String> {
    qa::run()
}

const TITLE: &str = "Fylura — Database upgrade";
const MESSAGE: &str = "Preparing your local search database";
const DETAILS: &str = "Checking available storage, updating search indexes and preparing exact source statistics. This may take several minutes. Your files are not changed.\n\nYou can cancel and retry when you next open Fylura. Please keep the app open until cancellation finishes.";

struct Worker {
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    receiver: Option<mpsc::Receiver<Result<Database, String>>>,
    result: Option<Result<Database, String>>,
}
impl Worker {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            cancel: Arc::new(AtomicBool::new(false)),
            receiver: None,
            result: None,
        }
    }
    // Called only after the native dialog has displayed and entered its message
    // loop. In particular, do not spawn this worker before creating the window.
    fn start(&mut self) {
        if self.receiver.is_some() || self.result.is_some() {
            return;
        }
        #[cfg(feature = "native-qa")]
        qa::starting();
        let path = self.path.clone();
        let cancel = self.cancel.clone();
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        let spawn=std::thread::Builder::new().name("database-upgrade".into()).spawn(move || {
            eprintln!("database_upgrade worker_started");
            #[cfg(feature = "native-qa")]
            qa::delay_worker();
            let result=std::panic::catch_unwind(||Database::open_with_upgrade_cancellation(path,cancel))
                .map_err(|_|"The database upgrade worker stopped unexpectedly. Restart Fylura to retry. SQLite will recover its transaction.".to_string())
                .and_then(|r|r.map_err(|e|e.to_string()));
            let _ = sender.send(result);
        });
        if let Err(error) = spawn {
            self.result = Some(Err(format!(
                "Cannot start the database upgrade worker: {error}"
            )));
        }
    }
    fn poll(&mut self) -> bool {
        if self.result.is_some() {
            return true;
        }
        if let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
                Ok(result) => self.result = Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.result = Some(Err(
                        "The upgrade worker disconnected. Restart Fylura to retry.".into(),
                    ))
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.result.is_some()
    }
    fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Even an unexpected native dialog failure must not leave an invisible
        // migration running after the recovery/exit decision.
        if self.result.is_none() {
            self.cancel();
            if let Some(receiver) = &self.receiver {
                let _ = receiver.recv();
            }
        }
    }
}

fn needs_upgrade(path: &std::path::Path) -> Result<bool, String> {
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(false);
    }
    // SQLite must resolve the committed WAL snapshot. Retry with recovery
    // access (never CREATE) if a hot sidecar prevents a read-only probe.
    let read = |flags| {
        let c = rusqlite::Connection::open_with_flags(path, flags)?;
        c.busy_timeout(std::time::Duration::from_millis(250))?;
        c.query_row::<i64, _, _>("PRAGMA user_version", [], |r| r.get(0))
    };
    let version = read(rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .or_else(|_| read(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE))
        .map_err(|error| {
            format!(
                "Cannot verify the database version. Retry after closing other writers. {error}"
            )
        })?;
    if version < 0 || version > i64::from(fylura_tauri::db::SUPPORTED_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported database schema version {version}. No upgrade was started."
        ));
    }
    Ok(version != 0 && version != i64::from(fylura_tauri::db::SUPPORTED_SCHEMA_VERSION))
}

pub fn open(path: PathBuf, background: bool) -> Result<Database, String> {
    let probe = needs_upgrade(&path);
    if !matches!(probe, Ok(true)) {
        match probe
            .and_then(|_| Database::open_current_or_new(&path).map_err(|error| error.to_string()))
        {
            Ok(db) => return Ok(db),
            Err(error) => {
                if background {
                    return Err(error);
                }
                #[cfg(windows)]
                if !windows::recover(&error, &path) {
                    return Err(error);
                }
                #[cfg(target_os = "macos")]
                if !macos::recover(&error, &path) {
                    return Err(error);
                }
            }
        }
    }
    if background {
        // An autostart/tray launch must not start an invisible multi-minute
        // upgrade or steal focus. A foreground launch resumes from user_version.
        return Err("Database upgrade pending. Open Fylura normally to review and start the upgrade; background indexing has not started.".into());
    }
    #[cfg(windows)]
    {
        windows::open(path)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = path;
        Err("Database upgrades require a supported native desktop platform.".into())
    }
}

fn recovery_message(error: &str, path: &std::path::Path) -> String {
    format!("The database could not be opened.\n\n{error}\n\nDatabase location: {}\n\nFree space on the database and system temporary volumes if storage is full, then choose Retry. Close other Fylura processes if the database is busy.\n\nIf the problem persists, exit all Fylura processes, then preserve the database together with any existing -wal and -shm files before contacting support. Do not delete indexes or change the schema version. A completed commit is retained; an interrupted transaction is recovered by SQLite at the next open.", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn probe_observes_wal_and_background_never_upgrades() {
        let path =
            std::env::temp_dir().join(format!("startup-probe-{}.sqlite", uuid::Uuid::new_v4()));
        assert!(!needs_upgrade(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            PRAGMA user_version=52; PRAGMA wal_checkpoint(PASSIVE);",
        )
        .unwrap();
        assert!(needs_upgrade(&path).unwrap());
        assert!(open(path.clone(), true).is_err());
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            52
        );
        c.pragma_update(
            None,
            "user_version",
            fylura_tauri::db::SUPPORTED_SCHEMA_VERSION,
        )
        .unwrap();
        assert!(!needs_upgrade(&path).unwrap());
        // Another opener can replace the source between probe and admission.
        c.pragma_update(None, "user_version", 52).unwrap();
        assert!(Database::open_current_or_new(&path).is_err());
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            52
        );
        c.pragma_update(None, "user_version", i32::MAX).unwrap();
        assert!(needs_upgrade(&path).is_err());
        drop(c);
        std::fs::remove_file(path).unwrap();
    }
}
