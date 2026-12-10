use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{status_key, Config, Site};
use crate::lines;
use crate::time::{day_key, start_of_day, Calendar, SECONDS_PER_MINUTE};
use crate::transcript::{self, Activity, LineEvent};

pub const SUBAGENT_MARKER: &str = "\\subagents\\";
pub const MINUTE_WINDOW: i64 = 24 * 60;
pub const FILE_KEEP_SECONDS: f64 = 3.0 * 24.0 * 3600.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileState {
    pub offset: u64,
    pub subagent: bool,
    pub touched: f64,
    pub last_event: Option<f64>,
    pub activity: Option<Activity>,
    pub model: Option<String>,
    pub cwd: Option<String>,
}

impl FileState {
    pub fn new(subagent: bool, touched: f64) -> FileState {
        FileState { offset: 0, subagent, touched, last_event: None, activity: None, model: None, cwd: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackerState {
    pub day: String,
    pub tokens: i64,
    pub minutes: BTreeSet<i64>,
    pub files: HashMap<String, FileState>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub status_key: String,
    pub model: Option<String>,
    pub site: Option<Site>,
    pub sessions: usize,
    pub tokens: i64,
    pub since: Option<f64>,
    pub last_event: Option<f64>,
}

pub struct Tracker {
    pub state: TrackerState,
    pub seen: HashSet<String>,
    newly_seen: Vec<String>,
    calendar: Box<dyn Calendar>,
}

impl Tracker {
    pub fn new(saved: Option<TrackerState>, seen: HashSet<String>, now: f64, calendar: Box<dyn Calendar>) -> Tracker {
        let day = day_key(now, calendar.as_ref());
        let (state, seen) = match saved {
            Some(saved) if saved.day == day => (saved, seen),
            Some(saved) => (TrackerState { day, tokens: 0, minutes: saved.minutes, files: saved.files }, HashSet::new()),
            None => (TrackerState { day, tokens: 0, minutes: BTreeSet::new(), files: HashMap::new() }, HashSet::new()),
        };
        Tracker { state, seen, newly_seen: Vec::new(), calendar }
    }

    pub fn minute(at: f64) -> i64 {
        (at / SECONDS_PER_MINUTE).floor() as i64
    }

    pub fn rollover(&mut self, now: f64) -> bool {
        let day = day_key(now, self.calendar.as_ref());
        if day == self.state.day {
            return false;
        }
        self.state.day = day;
        self.state.tokens = 0;
        self.seen.clear();
        self.newly_seen.clear();
        true
    }

    pub fn drain_newly_seen(&mut self) -> Vec<String> {
        std::mem::take(&mut self.newly_seen)
    }

    pub fn process(&mut self, path: &str, now: f64) {
        self.rollover(now);
        let mut file = self
            .state
            .files
            .get(path)
            .cloned()
            .unwrap_or_else(|| FileState::new(path.contains(SUBAGENT_MARKER), now));
        let today_start = start_of_day(now, self.calendar.as_ref());
        let now_minute = Tracker::minute(now);
        let offset = lines::read(Path::new(path), file.offset, |bytes| {
            if let Some(event) = transcript::parse_bytes(bytes) {
                self.apply(event, &mut file, today_start, now_minute);
            }
        });
        match offset {
            Some(offset) => {
                file.offset = offset;
                file.touched = now;
                self.state.files.insert(path.to_owned(), file);
            }
            None => {
                self.state.files.remove(path);
            }
        }
    }

    fn apply(&mut self, event: LineEvent, file: &mut FileState, today_start: f64, now_minute: i64) {
        if event.tokens > 0 && event.date >= today_start {
            if let Some(id) = &event.message_id {
                if self.seen.insert(id.clone()) {
                    self.state.tokens += event.tokens;
                    self.newly_seen.push(id.clone());
                }
            }
        }
        let Some(activity) = event.activity else { return };
        if event.sidechain {
            return;
        }
        let minute = Tracker::minute(event.date);
        if minute > now_minute - MINUTE_WINDOW {
            self.state.minutes.insert(minute);
        }
        if file.last_event.is_some_and(|last| event.date < last) {
            return;
        }
        file.last_event = Some(event.date);
        file.activity = Some(activity);
        if event.model.is_some() {
            file.model = event.model;
        }
        if event.cwd.is_some() {
            file.cwd = event.cwd;
        }
    }

    pub fn prune(&mut self, now: f64, gap_minutes: f64) {
        let file_limit = now - FILE_KEEP_SECONDS;
        self.state.files.retain(|_, file| file.touched >= file_limit);
        let now_minute = Tracker::minute(now);
        let mut keep_from = now_minute - MINUTE_WINDOW + 1;
        let newest = self.state.minutes.last().copied();
        if newest.is_some_and(|newest| (now_minute - newest) as f64 <= gap_minutes) {
            if let Some(start) = self.streak_start_minute(gap_minutes) {
                keep_from = keep_from.min(start);
            }
        }
        self.state.minutes.retain(|minute| *minute >= keep_from);
    }

    pub fn snapshot(&self, now: f64, config: &Config) -> Snapshot {
        let active_limit = now - config.active_minutes * SECONDS_PER_MINUTE;
        let sessions: Vec<(&FileState, f64)> = self
            .state
            .files
            .values()
            .filter(|file| !file.subagent)
            .filter_map(|file| file.last_event.map(|last| (file, last)))
            .collect();
        let active: Vec<(&FileState, f64)> = sessions.iter().copied().filter(|(_, last)| *last >= active_limit).collect();
        let latest = sessions.iter().copied().max_by(|left, right| left.1.total_cmp(&right.1));
        let focus = active.iter().copied().max_by(|left, right| {
            let left_working = left.0.activity != Some(Activity::Waiting);
            let right_working = right.0.activity != Some(Activity::Waiting);
            left_working.cmp(&right_working).then(left.1.total_cmp(&right.1))
        });
        let status_key = match focus.and_then(|(file, _)| file.activity.as_ref()) {
            Some(Activity::Tool(name)) => config.status_key_for_tool(name),
            Some(Activity::Thinking) => status_key::THINK.to_owned(),
            Some(Activity::Waiting) => status_key::WAIT.to_owned(),
            None => status_key::IDLE.to_owned(),
        };
        let source = focus.or(latest);
        let model = source
            .and_then(|(file, _)| file.model.as_deref())
            .or_else(|| latest.and_then(|(file, _)| file.model.as_deref()));
        Snapshot {
            status_key,
            model: transcript::display_model(model),
            site: config.site_for_cwd(source.and_then(|(file, _)| file.cwd.as_deref())).cloned(),
            sessions: active.len(),
            tokens: self.state.tokens,
            since: if focus.is_none() {
                latest.map(|(_, last)| last)
            } else {
                self.streak_start(config.streak_gap_minutes)
            },
            last_event: latest.map(|(_, last)| last),
        }
    }

    pub fn streak_start(&self, gap_minutes: f64) -> Option<f64> {
        self.streak_start_minute(gap_minutes).map(|minute| minute as f64 * SECONDS_PER_MINUTE)
    }

    fn streak_start_minute(&self, gap_minutes: f64) -> Option<i64> {
        let mut minutes = self.state.minutes.iter().rev();
        let mut start = *minutes.next()?;
        for minute in minutes {
            if (start - minute) as f64 > gap_minutes {
                break;
            }
            start = *minute;
        }
        Some(start)
    }
}
