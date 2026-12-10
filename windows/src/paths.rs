use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_NAME: &str = "clawdcord";
pub const CLI_EXE: &str = "clawdcord.exe";
pub const DAEMON_EXE: &str = "clawdcordw.exe";
pub const CONFIG_NAME: &str = "config.json";
pub const LOG_NAME: &str = "clawdcord.log";
pub const STATE_NAME: &str = "state";
pub const INSTANCE_NAME: &str = "Local\\clawdcord-daemon";
pub const STOP_EVENT_NAME: &str = "Local\\clawdcord-stop";
const LOCAL_APP_DATA: &str = "LOCALAPPDATA";

pub mod exit {
    pub const OK: i32 = 0;
    pub const FAILURE: i32 = 1;
    pub const USAGE: i32 = 64;
    pub const DATA: i32 = 65;
    pub const CONFIG: i32 = 78;
}

pub fn app_dir() -> Option<PathBuf> {
    std::env::var_os(LOCAL_APP_DATA).map(|base| PathBuf::from(base).join(APP_NAME))
}

pub fn config_file(dir: &Path) -> PathBuf {
    dir.join(CONFIG_NAME)
}

pub fn log_file(dir: &Path) -> PathBuf {
    dir.join(LOG_NAME)
}
