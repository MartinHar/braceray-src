//! `bookmarks.json` (next to `settings.json`): read on a worker at startup, written on a
//! background thread. Saves are snapshots of the store (cheap: entries are shared
//! `Arc`s); the writer serializes only the newest one when several are queued.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use braceray_core::bookmarks::BookmarkStore;

use crate::settings::write_atomic;

/// File name of the store.
pub const FILE_NAME: &str = "bookmarks.json";

enum Msg {
    Save(BookmarkStore),
    Flush(Sender<()>),
}

/// The bookmark store on disk and its in-memory copy.
#[derive(Debug)]
pub struct BookmarkFile {
    /// The loaded store (`None` until the loader finishes).
    store: Option<BookmarkStore>,
    loading: Option<Receiver<BookmarkStore>>,
    tx: Option<Sender<Msg>>,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Msg::Save(_) => "Save",
            Msg::Flush(_) => "Flush",
        })
    }
}

/// `bookmarks.json` in the folder of `settings`.
pub fn path_next_to(settings: &Path) -> PathBuf {
    settings.with_file_name(FILE_NAME)
}

impl BookmarkFile {
    /// Starts loading `path` on a worker; `None` keeps bookmarks in memory only. `wake`
    /// is called once the store is loaded.
    pub fn new(path: Option<PathBuf>, wake: impl Fn() + Send + 'static) -> Self {
        let Some(path) = path else {
            return BookmarkFile {
                store: Some(BookmarkStore::default()),
                loading: None,
                tx: None,
            };
        };
        let (load_tx, load_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel::<Msg>();
        let spawned = std::thread::Builder::new()
            .name("bookmarks-file".to_owned())
            .spawn(move || {
                let _ = load_tx.send(load(&path));
                wake();
                write_loop(&path, &rx);
            });
        match spawned {
            Ok(_) => BookmarkFile {
                store: None,
                loading: Some(load_rx),
                tx: Some(tx),
            },
            Err(e) => {
                tracing::warn!("bookmarks: can't start the file thread: {e}");
                BookmarkFile {
                    store: Some(BookmarkStore::default()),
                    loading: None,
                    tx: None,
                }
            }
        }
    }

    /// Picks up the loaded store (call every frame; never blocks).
    pub fn poll(&mut self) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(store) => {
                    self.store = Some(store);
                    self.loading = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.store = Some(BookmarkStore::default());
                    self.loading = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    /// The store, once loaded.
    pub fn store(&self) -> Option<&BookmarkStore> {
        self.store.as_ref()
    }

    /// Changes the store (if loaded) and saves it in the background.
    pub fn update(&mut self, change: impl FnOnce(&mut BookmarkStore) -> bool) {
        if let Some(store) = &mut self.store
            && change(store)
            && let Some(tx) = &self.tx
        {
            let _ = tx.send(Msg::Save(store.clone()));
        }
    }

    /// Waits until the store is loaded and every save so far is on disk (tests, exit).
    pub fn flush(&mut self) {
        if let Some(rx) = self.loading.take() {
            self.store = Some(rx.recv().unwrap_or_default());
        }
        if let Some(tx) = &self.tx {
            let (done_tx, done_rx) = mpsc::channel();
            if tx.send(Msg::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
    }
}

fn load(path: &Path) -> BookmarkStore {
    match std::fs::read_to_string(path) {
        Ok(text) => BookmarkStore::from_json(&text),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("bookmarks: can't read {}: {e}", path.display());
            }
            BookmarkStore::default()
        }
    }
}

/// Writes saves in order; of several queued saves only the last one is written.
fn write_loop(path: &Path, rx: &Receiver<Msg>) {
    while let Ok(msg) = rx.recv() {
        let mut latest = None;
        let mut flushes = Vec::new();
        let mut next = Some(msg);
        while let Some(m) = next {
            match m {
                Msg::Save(s) => latest = Some(s),
                Msg::Flush(done) => flushes.push(done),
            }
            next = rx.try_recv().ok();
        }
        if let Some(store) = latest
            && let Err(e) = write_atomic(path, &store.to_json())
        {
            tracing::warn!("bookmarks: can't save {}: {e}", path.display());
        }
        for done in flushes {
            let _ = done.send(());
        }
    }
}
