use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

use crate::tracker::TrackerState;

const STATE_NAME: &str = "state.json";
const STATE_TEMP_NAME: &str = "state.json.new";
const SEEN_PREFIX: &str = "seen-";
const SEEN_SUFFIX: &str = ".txt";
const NEWLINE: &str = "\n";

pub struct Store {
    pub directory: PathBuf,
}

impl Store {
    pub fn new(directory: PathBuf) -> Store {
        Store { directory }
    }

    fn seen_path(&self, day: &str) -> PathBuf {
        self.directory.join(format!("{SEEN_PREFIX}{day}{SEEN_SUFFIX}"))
    }

    pub fn load(&self) -> (Option<TrackerState>, HashSet<String>) {
        let state = fs::read(self.directory.join(STATE_NAME))
            .ok()
            .and_then(|data| serde_json::from_slice::<TrackerState>(&data).ok());
        let Some(state) = state else { return (None, HashSet::new()) };
        let text = fs::read_to_string(self.seen_path(&state.day)).unwrap_or_default();
        let seen = text.lines().filter(|line| !line.is_empty()).map(str::to_owned).collect();
        (Some(state), seen)
    }

    pub fn save(&self, state: &TrackerState, newly_seen: &[String]) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let temp = self.directory.join(STATE_TEMP_NAME);
        fs::write(&temp, serde_json::to_vec(state)?)?;
        fs::rename(&temp, self.directory.join(STATE_NAME))?;
        let seen_file = self.seen_path(&state.day);
        if !newly_seen.is_empty() {
            let mut file = OpenOptions::new().create(true).append(true).open(&seen_file)?;
            file.write_all((newly_seen.join(NEWLINE) + NEWLINE).as_bytes())?;
        }
        let current = seen_file.file_name();
        for entry in fs::read_dir(&self.directory)?.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(SEEN_PREFIX) && Some(name.as_os_str()) != current {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}
