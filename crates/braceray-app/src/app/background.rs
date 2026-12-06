//! Small background jobs of the app: the cache size and which recent files are missing.

use braceray_core::job::{JobEvent, JobHandle};

use super::BracerayApp;
use crate::ui::settings_page::CacheInfo;

impl BracerayApp {
    /// Takes the results of finished background jobs.
    pub(super) fn poll_background(&mut self) {
        if let Some(event) = self.cache_job.as_mut().and_then(|j| j.try_recv()) {
            self.cache_job = None;
            self.cache_info = match event {
                JobEvent::Done(bytes) => CacheInfo::Size(bytes),
                _ => CacheInfo::Size(0),
            };
        }
        if let Some(event) = self.recent_job.as_mut().and_then(|j| j.try_recv()) {
            self.recent_job = None;
            if let JobEvent::Done(missing) = event {
                self.missing_recent = missing;
            }
        }
    }

    /// Re-checks in the background which recent files are missing.
    pub(super) fn refresh_recent(&mut self) {
        let paths = self.settings.recent_files.clone();
        self.recent_job = Some(JobHandle::spawn(
            "recent-check",
            0,
            self.repaint(),
            move |_| Ok(paths.into_iter().filter(|p| !p.is_file()).collect()),
        ));
    }

    /// Measures the index cache folder in the background.
    pub(super) fn refresh_cache_size(&mut self) {
        let Some(cache) = self.index_cache() else {
            self.cache_info = CacheInfo::Unavailable;
            return;
        };
        self.cache_info = CacheInfo::Busy;
        self.cache_job = Some(JobHandle::spawn(
            "cache-size",
            0,
            self.repaint(),
            move |_| Ok(cache.total_bytes()),
        ));
    }
}
