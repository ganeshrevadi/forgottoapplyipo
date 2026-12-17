use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

/// Remembers which IPOs were already notified on which day, so running the
/// check multiple times a day does not send duplicate notifications.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct State {
    /// IST date (YYYY-MM-DD) -> set of IPO keys notified that day.
    #[serde(default)]
    pub notified: BTreeMap<String, BTreeSet<String>>,
}

impl State {
    /// Load state; a missing or corrupt file is treated as empty.
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(state) => state,
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "state file is unreadable; starting fresh");
                    State::default()
                }
            },
            Err(_) => State::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating state directory {}", parent.display()))?;
            }
        }
        let data = serde_json::to_vec_pretty(self).context("serialising state")?;
        let tmp = tmp_path(path);
        fs::write(&tmp, data).with_context(|| format!("writing {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }

    pub fn was_notified(&self, day: NaiveDate, key: &str) -> bool {
        self.notified
            .get(&day_key(day))
            .is_some_and(|keys| keys.contains(key))
    }

    pub fn mark(&mut self, day: NaiveDate, key: &str) {
        self.notified.entry(day_key(day)).or_default().insert(key.to_string());
    }

    /// Drop entries older than `keep_from` to keep the state file small.
    pub fn prune(&mut self, keep_from: NaiveDate) {
        let cutoff = day_key(keep_from);
        self.notified.retain(|day, _| day.as_str() >= cutoff.as_str());
    }
}

fn day_key(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_and_prunes_notified_keys() {
        let mut state = State::default();
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();

        assert!(!state.was_notified(d1, "dasra healthcare"));
        state.mark(d1, "dasra healthcare");
        assert!(state.was_notified(d1, "dasra healthcare"));
        assert!(!state.was_notified(d2, "dasra healthcare"));

        state.mark(d2, "svatantra microfin");
        state.prune(d2);
        assert!(!state.was_notified(d1, "dasra healthcare"));
        assert!(state.was_notified(d2, "svatantra microfin"));
    }

    #[test]
    fn round_trips_through_disk() {
        let dir = std::env::temp_dir().join(format!("forgottoapplyipo-test-{}", std::process::id()));
        let path = dir.join("nested").join("state.json");
        let _ = fs::remove_dir_all(&dir);

        let mut state = State::default();
        let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        state.mark(day, "alpha");
        state.save(&path).unwrap();

        let loaded = State::load(&path);
        assert!(loaded.was_notified(day, "alpha"));

        fs::write(&path, "not json").unwrap();
        let corrupt = State::load(&path);
        assert!(corrupt.notified.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
