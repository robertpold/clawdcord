use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::time;

const LOG_LIMIT: u64 = 1 << 20;
const OLD_EXTENSION: &str = "old";
const DEBUG_VARIABLE: &str = "CLAWDCORD_DEBUG";

struct LogState {
    path: Option<PathBuf>,
    last: String,
}

static STATE: Mutex<LogState> = Mutex::new(LogState { path: None, last: String::new() });

pub fn init(path: PathBuf) {
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > LOG_LIMIT) {
        let _ = fs::rename(&path, path.with_extension(OLD_EXTENSION));
    }
    if let Ok(mut state) = STATE.lock() {
        state.path = Some(path);
    }
}

pub fn report(message: &str) {
    let Ok(mut state) = STATE.lock() else { return };
    if state.last == message {
        return;
    }
    state.last = message.to_owned();
    let line = format!("{} {message}\n", time::iso(time::now()));
    match &state.path {
        Some(path) => {
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = file.write_all(line.as_bytes());
            }
        }
        None => eprint!("{line}"),
    }
}

pub fn debug_enabled() -> bool {
    std::env::var_os(DEBUG_VARIABLE).is_some()
}
