use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{FALSE, HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};

use crate::config::{self, Config};
use crate::ipc::{Attempt, Change, Discord, PIPE_PREFIX};
use crate::paths::{self, exit};
use crate::store::Store;
use crate::time::{self, LocalTime, SECONDS_PER_MINUTE};
use crate::tracker::{Snapshot, Tracker};
use crate::watch::{self, Watcher};
use crate::win::{self, Handle};
use crate::{log, presence, process};

const SAVE_DELAY: Duration = Duration::from_secs(60);
const MIN_SEND_INTERVAL: Duration = Duration::from_secs(4);
const STREAM_LATENCY: Duration = Duration::from_secs(2);
const CHECK_INTERVAL: Duration = Duration::from_secs(60);
const DEFAULT_CLAUDE_PROCESS: &str = "claude.exe";
const KEY_SEPARATOR: &str = "|";
const WAIT_SLOTS: usize = 4;
const MILLISECOND: Duration = Duration::from_millis(1);

#[derive(Clone, Copy)]
enum Source {
    Stop,
    Discord,
    Watch,
    Claude,
}

struct Session {
    tracker: Tracker,
    watcher: Option<Watcher>,
    pending: HashSet<String>,
    rescan: bool,
    flush_at: Option<Instant>,
}

pub struct Daemon {
    config: Config,
    store: Store,
    projects_dir: String,
    claude_process: String,
    discord: Discord,
    session: Option<Session>,
    claude: Option<Handle>,
    claude_running: bool,
    frame: i64,
    last_send: Option<Instant>,
    send_at: Option<Instant>,
    rotate_at: Option<Instant>,
    save_at: Option<Instant>,
    check_at: Option<Instant>,
    shown_key: Option<String>,
}

fn due(deadline: Option<Instant>, now: Instant) -> bool {
    deadline.is_some_and(|at| now >= at)
}

fn key(snapshot: &Snapshot) -> String {
    [
        snapshot.status_key.as_str(),
        snapshot.site.as_ref().map_or("", |site| site.label.as_str()),
        snapshot.model.as_deref().unwrap_or_default(),
    ]
    .join(KEY_SEPARATOR)
}

impl Daemon {
    pub fn new(config: Config, app_dir: &Path, pipe_prefix: &str) -> Daemon {
        let state_dir = config
            .state_dir
            .as_deref()
            .map_or_else(|| app_dir.join(paths::STATE_NAME), |dir| PathBuf::from(config::expand(dir)));
        let projects_dir = config::expand(&config.projects_dir).trim_end_matches('\\').to_owned();
        let claude_process = config.claude_process.clone().unwrap_or_else(|| DEFAULT_CLAUDE_PROCESS.to_owned());
        let discord = Discord::new(&config.client_id, pipe_prefix);
        Daemon {
            config,
            store: Store::new(state_dir),
            projects_dir,
            claude_process,
            discord,
            session: None,
            claude: None,
            claude_running: false,
            frame: 0,
            last_send: None,
            send_at: None,
            rotate_at: None,
            save_at: None,
            check_at: None,
            shown_key: None,
        }
    }

    pub fn run(mut self, stop: HANDLE) -> i32 {
        self.fire_timers(Instant::now());
        win::trim_memory();
        loop {
            self.fire_timers(Instant::now());
            let mut handles = [stop; WAIT_SLOTS];
            let mut sources = [Source::Stop; WAIT_SLOTS];
            let mut count = 1;
            let mut add = |handle: HANDLE, source: Source| {
                handles[count] = handle;
                sources[count] = source;
                count += 1;
            };
            if let Some(handle) = self.discord.wait_handle() {
                add(handle, Source::Discord);
            }
            if let Some(watcher) = self.session.as_ref().and_then(|session| session.watcher.as_ref()) {
                add(watcher.wait_handle(), Source::Watch);
            }
            if let Some(claude) = &self.claude {
                add(claude.raw(), Source::Claude);
            }
            let timeout = self.timeout(Instant::now());
            let result = unsafe { WaitForMultipleObjects(count as u32, handles.as_ptr(), FALSE, timeout) };
            if result == WAIT_FAILED {
                log::report("wait failed");
                self.shutdown();
                return exit::FAILURE;
            }
            let now = Instant::now();
            match sources[..count].get(result.wrapping_sub(WAIT_OBJECT_0) as usize) {
                Some(Source::Stop) => {
                    self.shutdown();
                    return exit::OK;
                }
                Some(Source::Discord) => self.discord_signal(now),
                Some(Source::Watch) => self.watch_signal(now),
                Some(Source::Claude) => {
                    self.claude = None;
                    self.refresh_claude(now);
                }
                None => {}
            }
        }
    }

    fn timeout(&self, now: Instant) -> u32 {
        let deadlines = [
            self.discord.retry_at(),
            self.session.as_ref().and_then(|session| session.flush_at),
            self.send_at,
            self.rotate_at,
            self.save_at,
            self.check_at,
        ];
        match deadlines.into_iter().flatten().min() {
            Some(at) => {
                let left = at.saturating_duration_since(now) + MILLISECOND;
                u32::try_from(left.as_millis()).map_or(INFINITE - 1, |millis| millis.min(INFINITE - 1))
            }
            None => INFINITE,
        }
    }

    fn fire_timers(&mut self, now: Instant) {
        if self.discord.connect_due(now) {
            self.connect(now);
        }
        if due(self.session.as_ref().and_then(|session| session.flush_at), now) {
            self.flush(now);
        }
        if due(self.rotate_at, now) {
            self.frame += 1;
            self.rotate_at = Some(now + Duration::from_secs_f64(self.config.rotate_seconds));
            self.request_send(now);
        }
        if due(self.send_at, now) {
            self.send_at = None;
            self.send_now(now);
        }
        if due(self.save_at, now) {
            self.save_at = None;
            self.save();
        }
        if due(self.check_at, now) {
            self.check_at = None;
            self.check(now);
        }
    }

    fn connect(&mut self, now: Instant) {
        match self.discord.try_connect(now) {
            Attempt::Connected | Attempt::Waiting => self.start_session(now),
            Attempt::Missing => {
                log::report("discord: not running");
                self.end_session();
            }
        }
    }

    fn catch_up_targets(&self, tracker: &Tracker, wall: f64) -> HashSet<String> {
        let since = time::start_of_day(wall, &LocalTime);
        let mut targets: HashSet<String> = watch::transcripts(Path::new(&self.projects_dir), since).into_iter().collect();
        targets.extend(tracker.state.files.keys().cloned());
        targets
    }

    fn start_session(&mut self, now: Instant) {
        if self.session.is_some() {
            return;
        }
        let (saved, seen) = self.store.load();
        let wall = time::now();
        let mut tracker = Tracker::new(saved, seen, wall, Box::new(LocalTime));
        let targets = self.catch_up_targets(&tracker, wall);
        for path in &targets {
            tracker.process(path, wall);
        }
        log::report(&format!(
            "caught up {} files in {:.1} s",
            targets.len(),
            now.elapsed().as_secs_f64()
        ));
        let watcher = Watcher::open(&self.projects_dir);
        if watcher.is_none() {
            log::report(&format!("waiting for {}", self.projects_dir));
        }
        self.session = Some(Session { tracker, watcher, pending: HashSet::new(), rescan: false, flush_at: None });
        self.schedule_save(now);
        self.refresh_claude(now);
        win::trim_memory();
    }

    fn end_session(&mut self) {
        if self.session.is_none() {
            return;
        }
        self.save();
        self.session = None;
        self.claude = None;
        self.claude_running = false;
        self.shown_key = None;
        self.send_at = None;
        self.rotate_at = None;
        self.save_at = None;
        self.check_at = None;
        win::trim_memory();
    }

    fn watch_signal(&mut self, now: Instant) {
        let Some(session) = self.session.as_mut() else { return };
        let Some(watcher) = session.watcher.as_mut() else { return };
        match watcher.collect() {
            Some(changes) => {
                session.pending.extend(changes.paths);
                session.rescan |= changes.overflow;
                if (session.rescan || !session.pending.is_empty()) && session.flush_at.is_none() {
                    session.flush_at = Some(now + STREAM_LATENCY);
                }
            }
            None => {
                session.watcher = None;
                log::report("transcript watch stopped");
                self.plan_check(now);
            }
        }
    }

    fn flush(&mut self, now: Instant) {
        let wall = time::now();
        let Some(session) = self.session.as_mut() else { return };
        session.flush_at = None;
        let mut targets: HashSet<String> = session.pending.drain().collect();
        let rescan = std::mem::take(&mut session.rescan);
        if rescan {
            let since = time::start_of_day(wall, &LocalTime);
            targets.extend(watch::transcripts(Path::new(&self.projects_dir), since));
            targets.extend(session.tracker.state.files.keys().cloned());
        }
        for path in &targets {
            session.tracker.process(path, wall);
        }
        self.schedule_save(now);
        if self.claude.is_none() {
            self.refresh_claude(now);
        }
        self.update(false, now);
    }

    fn check(&mut self, now: Instant) {
        let projects_dir = self.projects_dir.clone();
        if let Some(session) = self.session.as_mut() {
            if session.watcher.is_none() {
                session.watcher = Watcher::open(&projects_dir);
                if session.watcher.is_some() {
                    session.rescan = true;
                    session.flush_at = Some(now);
                }
            }
        }
        self.refresh_claude(now);
    }

    fn refresh_claude(&mut self, now: Instant) {
        if self.session.is_none() {
            return;
        }
        if self.claude.is_none() {
            self.claude = process::find(&self.claude_process);
        }
        let running = self.claude.is_some();
        if running != self.claude_running {
            self.claude_running = running;
            log::report(&format!("claude app running: {running}"));
            self.update(false, now);
        }
        self.plan_check(now);
    }

    fn plan_check(&mut self, now: Instant) {
        let watcher_missing = self.session.as_ref().is_some_and(|session| session.watcher.is_none());
        let needed = self.session.is_some() && (watcher_missing || self.claude.is_none());
        self.check_at = if needed { Some(self.check_at.unwrap_or(now + CHECK_INTERVAL)) } else { None };
    }

    fn discord_signal(&mut self, now: Instant) {
        match self.discord.on_signal(now) {
            Change::Ready => self.update(true, now),
            Change::Lost => {
                self.shown_key = None;
                self.update(true, now);
            }
            Change::Nothing => {}
        }
    }

    fn visible_snapshot(&mut self, now: Instant) -> Option<Snapshot> {
        let wall = time::now();
        let session = self.session.as_mut()?;
        let rolled = session.tracker.rollover(wall);
        let snapshot = session.tracker.snapshot(wall, &self.config);
        if rolled {
            self.schedule_save(now);
        }
        if !self.discord.is_ready() {
            return None;
        }
        let hide_after = self.config.hide_after_minutes * SECONDS_PER_MINUTE;
        let recent = snapshot.last_event.is_some_and(|last| wall - last < hide_after);
        (self.claude_running || recent).then_some(snapshot)
    }

    fn update(&mut self, force: bool, now: Instant) {
        let Some(snapshot) = self.visible_snapshot(now) else {
            self.hide(now);
            return;
        };
        if force || self.shown_key.as_deref() != Some(key(&snapshot).as_str()) {
            self.request_send(now);
        }
        self.start_rotation(now);
    }

    fn request_send(&mut self, now: Instant) {
        match self.last_send.map(|last| last + MIN_SEND_INTERVAL) {
            Some(allowed) if now < allowed => {
                if self.send_at.is_none() {
                    self.send_at = Some(allowed);
                }
            }
            _ => self.send_now(now),
        }
    }

    fn send_now(&mut self, now: Instant) {
        self.send_at = None;
        let Some(snapshot) = self.visible_snapshot(now) else {
            self.hide(now);
            return;
        };
        let Some(payload) = presence::payload(&snapshot, &self.config, self.frame) else {
            self.hide(now);
            return;
        };
        if !self.discord.set_activity(Some(presence::activity_json(&payload)), now) {
            self.shown_key = None;
            self.rotate_at = None;
            return;
        }
        if log::debug_enabled() {
            log::report(&format!("show: {} / {}", payload.details, payload.state));
        }
        self.last_send = Some(now);
        self.shown_key = Some(key(&snapshot));
        self.start_rotation(now);
    }

    fn hide(&mut self, now: Instant) {
        self.rotate_at = None;
        self.send_at = None;
        if self.shown_key.take().is_some() {
            self.discord.set_activity(None, now);
        }
    }

    fn start_rotation(&mut self, now: Instant) {
        if self.rotate_at.is_none() {
            self.rotate_at = Some(now + Duration::from_secs_f64(self.config.rotate_seconds));
        }
    }

    fn schedule_save(&mut self, now: Instant) {
        if self.save_at.is_none() {
            self.save_at = Some(now + SAVE_DELAY);
        }
    }

    fn save(&mut self) {
        let Some(session) = self.session.as_mut() else { return };
        session.tracker.prune(time::now(), self.config.streak_gap_minutes);
        let newly_seen = session.tracker.drain_newly_seen();
        if let Err(error) = self.store.save(&session.tracker.state, &newly_seen) {
            log::report(&format!("save failed: {error}"));
        }
        win::trim_memory();
    }

    fn shutdown(&mut self) {
        self.hide(Instant::now());
        self.save();
    }
}

pub fn main() -> i32 {
    run(true)
}

pub fn run_in_console() -> i32 {
    run(false)
}

fn run(background: bool) -> i32 {
    let Some(dir) = paths::app_dir() else { return exit::FAILURE };
    if let Err(error) = fs::create_dir_all(&dir) {
        log::report(&format!("cannot create {}: {error}", dir.display()));
        return exit::FAILURE;
    }
    if background {
        log::init(paths::log_file(&dir));
    }
    let Some(instance) = win::single_instance(paths::INSTANCE_NAME) else {
        log::report("already running");
        return exit::OK;
    };
    let Some(stop) = win::event(true, Some(paths::STOP_EVENT_NAME)) else {
        log::report("cannot create the stop event");
        return exit::FAILURE;
    };
    if !background {
        win::stop_on_console_close(&stop);
    }
    win::run_efficiently();
    let config = match Config::load(&paths::config_file(&dir)) {
        Ok(config) => config,
        Err(error) => {
            log::report(&format!("config error: {error}"));
            return exit::CONFIG;
        }
    };
    log::report(&format!("clawdcord {} started", paths::VERSION));
    let code = Daemon::new(config, &dir, PIPE_PREFIX).run(stop.raw());
    log::report("stopped");
    drop(instance);
    code
}
