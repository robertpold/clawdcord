use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, DETACHED_PROCESS};

use crate::config::{self, Config};
use crate::paths::{self, exit};
use crate::{daemon, win};

const EXAMPLE_CONFIG: &str = include_str!("../../config.example.json");
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const CLIENT_ID_KEY: &str = "\"clientId\"";
const STOP_WAIT: Duration = Duration::from_secs(5);
const STOP_POLL: Duration = Duration::from_millis(100);
const LOG_TAIL: usize = 8;
const SHELL: &str = "cmd.exe";
const DELETE_LATER: &str = "ping -n 3 127.0.0.1 >nul & rmdir /s /q";

const USAGE: &str = "clawdcord shows what Claude is doing in your Discord status.

  clawdcord install <ID>   set it up with your Discord Application ID and start it with Windows
  clawdcord status         show whether it runs and the last lines of its log
  clawdcord stop           stop it until you sign in to Windows again
  clawdcord start          start it again
  clawdcord remove         stop it and delete it from this PC
  clawdcord run            run it in this window and print the log";

pub fn main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None => ask_and_install(),
        Some("install") if args.len() <= 2 => install(args.get(1).map(String::as_str)),
        Some("remove" | "uninstall") => remove(),
        Some("status") => status(),
        Some("stop") => stop(),
        Some("start") => start(),
        Some("run") => daemon::run_in_console(),
        Some("version" | "--version" | "-V") => {
            println!("clawdcord {}", paths::VERSION);
            exit::OK
        }
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            exit::OK
        }
        Some(_) => {
            eprintln!("{USAGE}");
            exit::USAGE
        }
    }
}

fn ask_and_install() -> i32 {
    println!("{USAGE}\n");
    print!("Paste your Discord Application ID and press Enter: ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let code = match io::stdin().lock().read_line(&mut line) {
        Ok(_) if !line.trim().is_empty() => install(Some(line.trim())),
        _ => exit::USAGE,
    };
    print!("\nPress Enter to close.");
    let _ = io::stdout().flush();
    let _ = io::stdin().lock().read_line(&mut line);
    code
}

fn app_dir() -> Result<PathBuf, String> {
    paths::app_dir().ok_or_else(|| "LOCALAPPDATA is not set".to_owned())
}

fn report(result: Result<(), (i32, String)>) -> i32 {
    match result {
        Ok(()) => exit::OK,
        Err((code, message)) => {
            eprintln!("{message}");
            code
        }
    }
}

fn failure(message: String) -> (i32, String) {
    (exit::FAILURE, message)
}

fn install(id: Option<&str>) -> i32 {
    report(install_steps(id))
}

fn install_steps(id: Option<&str>) -> Result<(), (i32, String)> {
    if let Some(id) = id {
        if !config::is_client_id(id) {
            return Err((exit::DATA, "The Discord Application ID is 17-20 digits.".to_owned()));
        }
    }
    let dir = app_dir().map_err(failure)?;
    fs::create_dir_all(&dir).map_err(|error| failure(format!("Cannot create {}: {error}", dir.display())))?;
    stop_daemon();
    copy_programs(&dir).map_err(failure)?;
    let config_path = paths::config_file(&dir);
    write_config(&config_path, id)?;
    set_autostart(&dir.join(paths::DAEMON_EXE)).map_err(failure)?;
    launch(&dir).map_err(failure)?;
    println!("clawdcord {} is installed and running. It starts with Windows.", paths::VERSION);
    println!("Open Discord and work with Claude: your status shows up in a few seconds.");
    println!("Settings: {}", config_path.display());
    println!("Log: {}", paths::log_file(&dir).display());
    Ok(())
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn copy_programs(dir: &Path) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|error| format!("Cannot find this program: {error}"))?;
    let source = current.parent().ok_or("Cannot find this program's folder")?;
    for name in [paths::CLI_EXE, paths::DAEMON_EXE] {
        let from = source.join(name);
        let to = dir.join(name);
        if !from.exists() {
            return Err(format!("{name} must be in the same folder as {}", paths::CLI_EXE));
        }
        if same_file(&from, &to) {
            continue;
        }
        fs::copy(&from, &to).map_err(|error| format!("Cannot copy {name}: {error}"))?;
    }
    Ok(())
}

pub fn with_client_id(text: &str, id: &str) -> Option<String> {
    let key = text.find(CLIENT_ID_KEY)? + CLIENT_ID_KEY.len();
    let rest = &text[key..];
    let colon = rest.find(|symbol: char| !symbol.is_whitespace())?;
    if !rest[colon..].starts_with(':') {
        return None;
    }
    let after_colon = &rest[colon + 1..];
    let quote = after_colon.find(|symbol: char| !symbol.is_whitespace())?;
    if !after_colon[quote..].starts_with('"') {
        return None;
    }
    let value_start = key + colon + 1 + quote + 1;
    let value_length = text[value_start..].find('"')?;
    Some(format!("{}{id}{}", &text[..value_start], &text[value_start + value_length..]))
}

fn write_config(path: &Path, id: Option<&str>) -> Result<(), (i32, String)> {
    let existing = fs::read_to_string(path).ok();
    let mut text = existing.clone().unwrap_or_else(|| EXAMPLE_CONFIG.to_owned());
    if let Some(id) = id {
        text = with_client_id(&text, id)
            .ok_or_else(|| (exit::CONFIG, format!("{} has no \"clientId\" line", path.display())))?;
    }
    let config = Config::from_json(text.as_bytes()).map_err(|error| (exit::CONFIG, format!("{}: {error}", path.display())))?;
    if let Err(error) = config.validate() {
        let hint = if id.is_none() { "\nRun: clawdcord install <Discord Application ID>" } else { "" };
        return Err((exit::CONFIG, format!("{}: {error}{hint}", path.display())));
    }
    if existing.as_deref() != Some(text.as_str()) {
        fs::write(path, &text).map_err(|error| failure(format!("Cannot write {}: {error}", path.display())))?;
    }
    Ok(())
}

fn set_autostart(daemon: &Path) -> Result<(), String> {
    let command = win::wide(format!("\"{}\"", daemon.display()));
    let key = win::wide(RUN_KEY);
    let name = win::wide(paths::APP_NAME);
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            command.as_ptr().cast(),
            (command.len() * size_of::<u16>()) as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Cannot turn on start with Windows (error {status})"))
    }
}

fn autostart_on() -> bool {
    let key = win::wide(RUN_KEY);
    let name = win::wide(paths::APP_NAME);
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut())
    };
    status == ERROR_SUCCESS
}

fn remove_autostart() {
    let key = win::wide(RUN_KEY);
    let name = win::wide(paths::APP_NAME);
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
}

fn launch(dir: &Path) -> Result<(), String> {
    let daemon = dir.join(paths::DAEMON_EXE);
    win::spawn_detached(&daemon, "", dir, DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| win::spawn_detached(&daemon, "", dir, DETACHED_PROCESS))
        .map_err(|error| format!("Cannot start {}: {error}", paths::DAEMON_EXE))
}

fn running() -> bool {
    win::instance_exists(paths::INSTANCE_NAME)
}

fn stop_daemon() -> bool {
    if !win::signal(paths::STOP_EVENT_NAME) {
        return false;
    }
    let started = Instant::now();
    while running() && started.elapsed() < STOP_WAIT {
        sleep(STOP_POLL);
    }
    true
}

fn stop() -> i32 {
    if stop_daemon() {
        println!("Stopped. It starts again when you sign in to Windows. To turn it off for good: clawdcord remove");
    } else {
        println!("It is not running.");
    }
    exit::OK
}

fn start() -> i32 {
    if running() {
        println!("It is already running.");
        return exit::OK;
    }
    let result = app_dir().and_then(|dir| {
        if dir.join(paths::DAEMON_EXE).exists() {
            launch(&dir)
        } else {
            Err("It is not installed. Run: clawdcord install <Discord Application ID>".to_owned())
        }
    });
    match result {
        Ok(()) => {
            println!("Started.");
            exit::OK
        }
        Err(message) => {
            eprintln!("{message}");
            exit::FAILURE
        }
    }
}

fn status() -> i32 {
    let Ok(dir) = app_dir() else { return exit::FAILURE };
    println!("clawdcord {}", paths::VERSION);
    println!("Running: {}", if running() { "yes" } else { "no" });
    println!("Starts with Windows: {}", if autostart_on() { "yes" } else { "no" });
    println!("Settings: {}", paths::config_file(&dir).display());
    let log_path = paths::log_file(&dir);
    println!("Log: {}", log_path.display());
    if let Ok(text) = fs::read_to_string(&log_path) {
        let lines: Vec<&str> = text.lines().collect();
        for line in &lines[lines.len().saturating_sub(LOG_TAIL)..] {
            println!("  {line}");
        }
    }
    exit::OK
}

fn remove() -> i32 {
    stop_daemon();
    remove_autostart();
    let Ok(dir) = app_dir() else { return exit::FAILURE };
    let inside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .is_some_and(|folder| same_file(&folder, &dir));
    let result = if inside {
        win::spawn_detached(
            Path::new(SHELL),
            &format!("/c {DELETE_LATER} \"{}\"", dir.display()),
            &std::env::temp_dir(),
            CREATE_NO_WINDOW,
        )
    } else if dir.exists() {
        fs::remove_dir_all(&dir)
    } else {
        Ok(())
    };
    match result {
        Ok(()) => {
            println!("clawdcord is removed from this PC.");
            exit::OK
        }
        Err(error) => {
            eprintln!("Stopped and removed from start with Windows, but cannot delete {}: {error}", dir.display());
            exit::FAILURE
        }
    }
}
