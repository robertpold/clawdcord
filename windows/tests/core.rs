use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

use clawdcord::config::{self, Config, PluralText, TextLanguage, Texts};
use clawdcord::install::with_client_id;
use clawdcord::presence;
use clawdcord::store::Store;
use clawdcord::time::{self, FixedOffset};
use clawdcord::tracker::{FileState, Snapshot, Tracker, TrackerState};
use clawdcord::transcript::{self, Activity};
use clawdcord::{ipc, lines};

const CONFIG_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../config.example.json");
const OFFSET: i64 = 2 * 3600;
const NOW_TEXT: &str = "2026-11-26T12:00:00Z";
const REAL_ID: &str = "1234567890123456789";
const MODEL: &str = "claude-opus-5-5";

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn now() -> f64 {
    transcript::parse_timestamp(NOW_TEXT).unwrap()
}

fn site_root() -> String {
    config::expand("~/Developer/my-site")
}

fn usage() -> Value {
    json!({ "input_tokens": 10, "cache_creation_input_tokens": 20, "cache_read_input_tokens": 30, "output_tokens": 40 })
}

fn russian_texts() -> Texts {
    Texts {
        title: "Claude".to_owned(),
        language: TextLanguage::Ru,
        sessions: PluralText {
            one: "{n} сессия в работе".to_owned(),
            few: Some("{n} сессии в работе".to_owned()),
            many: "{n} сессий в работе".to_owned(),
        },
        tokens: PluralText {
            one: "{n} токен сегодня".to_owned(),
            few: Some("{n} токена сегодня".to_owned()),
            many: "{n} токенов сегодня".to_owned(),
        },
        thousand: "{n} тыс.".to_owned(),
        million: "{n} млн".to_owned(),
        billion: "{n} млрд".to_owned(),
    }
}

fn example() -> Value {
    serde_json::from_str(&fs::read_to_string(CONFIG_PATH).unwrap()).unwrap()
}

fn config() -> Config {
    Config::from_json(&fs::read(CONFIG_PATH).unwrap()).unwrap()
}

fn assistant_with(id: &str, at: &str, blocks: Value, stop: Option<&str>, cwd: &str, model: &str) -> Vec<u8> {
    let message = json!({ "id": id, "model": model, "content": blocks, "usage": usage(), "stop_reason": stop });
    json!({ "type": "assistant", "timestamp": at, "cwd": cwd, "isSidechain": false, "message": message })
        .to_string()
        .into_bytes()
}

fn assistant(id: &str, at: &str, blocks: Value, stop: Option<&str>) -> Vec<u8> {
    assistant_with(id, at, blocks, stop, &format!("{}/.claude/worktrees/x", site_root()), MODEL)
}

fn user(at: &str, content: Value, meta: bool) -> Vec<u8> {
    json!({ "type": "user", "timestamp": at, "isMeta": meta, "message": { "role": "user", "content": content } })
        .to_string()
        .into_bytes()
}

fn unique(suffix: &str) -> PathBuf {
    let number = COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!("clawdcord-core-{}-{number}{suffix}", std::process::id()))
}

fn temp_file(lines: &[Vec<u8>], trailing_newline: bool) -> String {
    let path = unique(".jsonl");
    let mut data = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        data.extend_from_slice(line);
        if index + 1 < lines.len() || trailing_newline {
            data.push(b'\n');
        }
    }
    fs::write(&path, data).unwrap();
    path.to_string_lossy().into_owned()
}

fn append(path: &str, text: &str) {
    OpenOptions::new().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
}

fn tracker() -> Tracker {
    Tracker::new(None, HashSet::new(), now(), Box::new(FixedOffset(OFFSET)))
}

fn file(subagent: bool, last_event: f64, activity: Activity, model: Option<&str>, cwd: Option<String>) -> FileState {
    FileState {
        offset: 0,
        subagent,
        touched: now(),
        last_event: Some(last_event),
        activity: Some(activity),
        model: model.map(str::to_owned),
        cwd,
    }
}

fn state(files: Vec<(&str, FileState)>, minutes: BTreeSet<i64>) -> Tracker {
    let files: HashMap<String, FileState> = files.into_iter().map(|(name, file)| (name.to_owned(), file)).collect();
    let saved = TrackerState { day: "2026-11-26".to_owned(), tokens: 5, minutes, files };
    Tracker::new(Some(saved), HashSet::new(), now(), Box::new(FixedOffset(OFFSET)))
}

fn load_value(value: &Value) -> Result<Config, String> {
    let path = unique(".json");
    fs::write(&path, value.to_string()).unwrap();
    let result = Config::load(&path);
    let _ = fs::remove_file(&path);
    result
}

fn config_with_buttons(buttons: Option<Value>) -> Result<Config, String> {
    let mut object = example();
    object["clientId"] = json!(REAL_ID);
    match buttons {
        Some(buttons) => object["buttons"] = buttons,
        None => {
            object.as_object_mut().unwrap().remove("buttons");
        }
    }
    load_value(&object)
}

fn github_button() -> Value {
    json!({ "label": "GitHub", "url": "https://github.com/example" })
}

fn snapshot(status: &str, model: Option<&str>, site_cwd: Option<String>, sessions: usize, tokens: i64) -> Snapshot {
    Snapshot {
        status_key: status.to_owned(),
        model: model.map(str::to_owned),
        site: config().site_for_cwd(site_cwd.as_deref()).cloned(),
        sessions,
        tokens,
        since: None,
        last_event: None,
    }
}

#[test]
fn test_display_model_known_ids_short_names() {
    assert_eq!(transcript::display_model(Some("claude-opus-5-5")).as_deref(), Some("Opus 5.5"));
    assert_eq!(transcript::display_model(Some("claude-sonnet-4-5-20250929")).as_deref(), Some("Sonnet 4.5"));
    assert_eq!(transcript::display_model(Some("claude-3-5-sonnet-20241022")).as_deref(), Some("Sonnet 3.5"));
    assert_eq!(transcript::display_model(Some("claude-opus-4-6[1m]")).as_deref(), Some("Opus 4.6"));
    assert_eq!(transcript::display_model(Some("claude-fable-5-2")).as_deref(), Some("Fable 5.2"));
}

#[test]
fn test_display_model_bad_input_none() {
    assert_eq!(transcript::display_model(Some("<synthetic>")), None);
    assert_eq!(transcript::display_model(None), None);
    assert_eq!(transcript::display_model(Some("claude-")), None);
}

#[test]
fn test_parse_timestamp_formats_exact_dates() {
    let base = transcript::parse_timestamp("2026-11-26T10:00:00Z").unwrap();
    assert_eq!(base, 1_795_687_200.0);
    assert_eq!(transcript::parse_timestamp("2026-11-26T10:00:00.250Z"), Some(base + 0.25));
    assert_eq!(transcript::parse_timestamp("2026-11-26T12:00:00+02:00"), Some(base));
    assert_eq!(transcript::parse_timestamp("garbage"), None);
    assert_eq!(transcript::parse_timestamp(""), None);
}

#[test]
fn test_parse_assistant_tool_use_tool_activity_and_tokens() {
    let line = assistant("m1", "2026-11-26T11:00:00.000Z", json!([{ "type": "tool_use", "name": "Edit" }]), Some("tool_use"));
    let event = transcript::parse(&line).unwrap();
    assert_eq!(event.activity, Some(Activity::Tool("Edit".to_owned())));
    assert_eq!(event.tokens, 100);
    assert_eq!(event.model.as_deref(), Some(MODEL));
    assert_eq!(event.message_id.as_deref(), Some("m1"));
}

#[test]
fn test_parse_assistant_stops_thinking_or_waiting() {
    let at = "2026-11-26T11:00:00Z";
    let cwd = site_root();
    let thinking = assistant("m", at, json!([{ "type": "thinking" }]), Some("tool_use"));
    let streaming = assistant("m", at, json!([{ "type": "text", "text": "a" }]), None);
    let done = assistant("m", at, json!([{ "type": "text", "text": "a" }]), Some("end_turn"));
    let synthetic = assistant_with("m", at, json!([{ "type": "text", "text": "err" }]), Some("stop_sequence"), &cwd, "<synthetic>");
    assert_eq!(transcript::parse(&thinking).unwrap().activity, Some(Activity::Thinking));
    assert_eq!(transcript::parse(&streaming).unwrap().activity, Some(Activity::Thinking));
    assert_eq!(transcript::parse(&done).unwrap().activity, Some(Activity::Waiting));
    assert_eq!(transcript::parse(&synthetic).unwrap().activity, Some(Activity::Waiting));
    assert_eq!(transcript::parse(&synthetic).unwrap().model, None);
}

#[test]
fn test_parse_user_lines_activity_by_content() {
    let at = "2026-11-26T11:00:00Z";
    let activity = |content: Value| transcript::parse(&user(at, content, false)).unwrap().activity;
    assert_eq!(activity(json!([{ "type": "tool_result", "content": "x" }])), Some(Activity::Thinking));
    assert_eq!(activity(json!("сделай сайт")), Some(Activity::Thinking));
    assert_eq!(activity(json!([{ "type": "text", "text": "[Request interrupted by user]" }])), Some(Activity::Waiting));
    assert_eq!(activity(json!("<command-name>/model</command-name>")), Some(Activity::Waiting));
    let meta = transcript::parse(&user(at, json!("hook"), true));
    assert!(meta.is_some());
    assert_eq!(meta.unwrap().activity, None);
}

#[test]
fn test_parse_other_line_types_none() {
    let snapshot = json!({ "type": "file-history-snapshot", "timestamp": "2026-11-26T11:00:00Z" }).to_string();
    assert_eq!(transcript::parse(snapshot.as_bytes()), None);
    assert_eq!(transcript::parse(b"not json"), None);
    assert_eq!(transcript::parse(br#"{"type":"summary","message":{}}"#), None);
    assert_eq!(transcript::parse_bytes(br#"{"type":"progress","timestamp":"2026-11-26T11:00:00Z"}"#), None);
}

#[test]
fn test_line_reader_partial_line_not_consumed_until_newline() {
    let path = temp_file(&[b"a".to_vec(), b"bb".to_vec(), b"ccc".to_vec()], false);
    let mut seen: Vec<String> = Vec::new();
    let first = lines::read(PathBuf::from(&path).as_path(), 0, |line| seen.push(String::from_utf8_lossy(line).into_owned()));
    assert_eq!(seen, ["a", "bb"]);
    assert_eq!(first, Some(5));
    append(&path, "\n");
    seen.clear();
    let second = lines::read(PathBuf::from(&path).as_path(), 5, |line| seen.push(String::from_utf8_lossy(line).into_owned()));
    assert_eq!(seen, ["ccc"]);
    assert_eq!(second, Some(9));
}

#[test]
fn test_line_reader_offset_past_end_restarts_missing_file_none() {
    let path = temp_file(&[b"a".to_vec()], true);
    let mut seen: Vec<String> = Vec::new();
    let offset = lines::read(PathBuf::from(&path).as_path(), 100, |line| seen.push(String::from_utf8_lossy(line).into_owned()));
    assert_eq!(offset, Some(2));
    assert_eq!(seen, ["a"]);
    assert_eq!(lines::read(PathBuf::from(r"C:\nonexistent\x.jsonl").as_path(), 0, |_| {}), None);
}

#[test]
fn test_process_same_message_in_two_lines_counts_tokens_once() {
    let path = temp_file(
        &[
            assistant("m1", "2026-11-26T11:00:00.000Z", json!([{ "type": "thinking" }]), Some("tool_use")),
            assistant("m1", "2026-11-26T11:00:00.100Z", json!([{ "type": "tool_use", "name": "Edit" }]), Some("tool_use")),
        ],
        true,
    );
    let mut tracker = tracker();
    tracker.process(&path, now());
    assert_eq!(tracker.state.tokens, 100);
    assert_eq!(tracker.state.files[&path].activity, Some(Activity::Tool("Edit".to_owned())));
    assert_eq!(tracker.drain_newly_seen(), ["m1"]);
    assert!(tracker.drain_newly_seen().is_empty());
}

#[test]
fn test_process_line_before_local_midnight_not_counted() {
    let path = temp_file(
        &[
            assistant("old", "2026-11-25T21:30:00Z", json!([{ "type": "text", "text": "a" }]), Some("end_turn")),
            assistant("new", "2026-11-25T22:30:00Z", json!([{ "type": "text", "text": "a" }]), Some("end_turn")),
        ],
        true,
    );
    let mut tracker = tracker();
    tracker.process(&path, now());
    assert_eq!(tracker.state.tokens, 100);
    assert_eq!(tracker.seen, HashSet::from(["new".to_owned()]));
}

#[test]
fn test_process_partial_line_counted_after_newline() {
    let line = assistant("m1", "2026-11-26T11:00:00Z", json!([{ "type": "tool_use", "name": "Bash" }]), Some("tool_use"));
    let path = temp_file(&[line.clone()], false);
    let mut tracker = tracker();
    tracker.process(&path, now());
    assert_eq!(tracker.state.tokens, 0);
    assert_eq!(tracker.state.files[&path].offset, 0);
    append(&path, "\n");
    tracker.process(&path, now());
    assert_eq!(tracker.state.tokens, 100);
    assert_eq!(tracker.state.files[&path].offset, line.len() as u64 + 1);
}

#[test]
fn test_process_file_rewritten_shorter_rereads_without_double_count() {
    let first = assistant("m1", "2026-11-26T11:00:00Z", json!([{ "type": "tool_use", "name": "Read" }]), Some("tool_use"));
    let second = assistant("m2", "2026-11-26T11:01:00Z", json!([{ "type": "tool_use", "name": "Read" }]), Some("tool_use"));
    let path = temp_file(&[first.clone(), second], true);
    let mut tracker = tracker();
    tracker.process(&path, now());
    assert_eq!(tracker.state.tokens, 200);
    fs::write(&path, [first.as_slice(), b"\n"].concat()).unwrap();
    tracker.process(&path, now());
    assert_eq!(tracker.state.tokens, 200);
    assert_eq!(tracker.state.files[&path].offset, first.len() as u64 + 1);
}

#[test]
fn test_process_deleted_file_forgotten() {
    let path = temp_file(&[b"{}".to_vec()], true);
    let mut tracker = tracker();
    tracker.process(&path, now());
    assert!(tracker.state.files.contains_key(&path));
    fs::remove_file(&path).unwrap();
    tracker.process(&path, now());
    assert!(!tracker.state.files.contains_key(&path));
}

#[test]
fn test_rollover_next_day_resets_tokens_keeps_files() {
    let path = temp_file(&[assistant("m1", "2026-11-26T11:00:00Z", json!([]), Some("end_turn"))], true);
    let mut tracker = tracker();
    tracker.process(&path, now());
    assert!(!tracker.rollover(now()));
    assert!(tracker.rollover(now() + 86_400.0));
    assert_eq!(tracker.state.tokens, 0);
    assert!(tracker.seen.is_empty());
    assert!(tracker.state.files.contains_key(&path));
}

#[test]
fn test_init_saved_state_from_other_day_starts_at_zero() {
    let saved = TrackerState { day: "2026-11-25".to_owned(), tokens: 500, minutes: BTreeSet::from([1]), files: HashMap::new() };
    let seen = HashSet::from(["x".to_owned()]);
    let stale = Tracker::new(Some(saved), seen.clone(), now(), Box::new(FixedOffset(OFFSET)));
    assert_eq!(stale.state.tokens, 0);
    assert!(stale.seen.is_empty());
    let today = TrackerState { day: "2026-11-26".to_owned(), tokens: 500, minutes: BTreeSet::new(), files: HashMap::new() };
    assert_eq!(Tracker::new(Some(today), seen, now(), Box::new(FixedOffset(OFFSET))).state.tokens, 500);
}

#[test]
fn test_snapshot_working_session_beats_newer_waiting_subagents_not_counted() {
    let config = config();
    let at = now();
    let snapshot = state(
        vec![
            ("a", file(false, at - 60.0, Activity::Tool("Edit".to_owned()), Some(MODEL), Some(format!("{}/.claude/worktrees/w", site_root())))),
            ("b", file(false, at - 10.0, Activity::Waiting, Some("claude-sonnet-4-5"), Some(r"C:\tmp\school".to_owned()))),
            ("c", file(true, at - 5.0, Activity::Thinking, None, None)),
        ],
        BTreeSet::new(),
    )
    .snapshot(at, &config);
    assert_eq!(snapshot.status_key, "code");
    assert_eq!(snapshot.sessions, 2);
    assert_eq!(snapshot.site.map(|site| site.label).as_deref(), Some("example.com"));
    assert_eq!(snapshot.model.as_deref(), Some("Opus 5.5"));
    assert_eq!(snapshot.tokens, 5);
}

#[test]
fn test_snapshot_only_waiting_wait_status_no_site_for_other_folder() {
    let at = now();
    let snapshot = state(
        vec![("b", file(false, at - 10.0, Activity::Waiting, Some("claude-sonnet-4-5"), Some(format!("{}Other", site_root()))))],
        BTreeSet::new(),
    )
    .snapshot(at, &config());
    assert_eq!(snapshot.status_key, "wait");
    assert_eq!(snapshot.site, None);
}

#[test]
fn test_snapshot_stale_session_idle_since_last_event() {
    let at = now();
    let last = at - 11.0 * 60.0;
    let snapshot = state(
        vec![("a", file(false, last, Activity::Tool("Edit".to_owned()), Some(MODEL), Some(site_root())))],
        BTreeSet::new(),
    )
    .snapshot(at, &config());
    assert_eq!(snapshot.status_key, "idle");
    assert_eq!(snapshot.sessions, 0);
    assert_eq!(snapshot.since, Some(last));
    assert_eq!(snapshot.site.map(|site| site.label).as_deref(), Some("example.com"));
}

#[test]
fn test_snapshot_no_sessions_idle_without_model() {
    let snapshot = state(Vec::new(), BTreeSet::new()).snapshot(now(), &config());
    assert_eq!(snapshot.status_key, "idle");
    assert_eq!(snapshot.model, None);
    assert_eq!(snapshot.since, None);
    assert_eq!(snapshot.last_event, None);
}

#[test]
fn test_snapshot_streak_starts_after_last_long_gap() {
    let at = now();
    let minute = Tracker::minute(at);
    let snapshot = state(
        vec![("a", file(false, at, Activity::Thinking, None, None))],
        BTreeSet::from([minute, minute - 4, minute - 5, minute - 30]),
    )
    .snapshot(at, &config());
    assert_eq!(snapshot.since, Some((minute - 5) as f64 * 60.0));
}

#[test]
fn test_prune_streak_longer_than_day_keeps_streak_start() {
    let at = now();
    let minute = Tracker::minute(at);
    let start = minute - 25 * 60;
    let mut tracker = state(
        vec![("a", file(false, at, Activity::Thinking, None, None))],
        (start..=minute).step_by(15).collect(),
    );
    tracker.prune(at, 20.0);
    assert_eq!(tracker.state.minutes.first().copied(), Some(start));
    assert_eq!(tracker.snapshot(at, &config()).since, Some(start as f64 * 60.0));
}

#[test]
fn test_prune_finished_streak_older_than_day_dropped() {
    let at = now();
    let minute = Tracker::minute(at);
    let mut minutes: BTreeSet<i64> = (minute - 30 * 60..=minute - 25 * 60).step_by(15).collect();
    minutes.insert(minute - 60);
    let mut tracker = state(Vec::new(), minutes);
    tracker.prune(at, 20.0);
    assert_eq!(tracker.state.minutes, BTreeSet::from([minute - 60]));
}

#[test]
fn test_status_key_tool_names_mapped() {
    let config = config();
    assert_eq!(config.status_key_for_tool("Edit"), "code");
    assert_eq!(config.status_key_for_tool("mcp__Claude_Browser__navigate"), "browser");
    assert_eq!(config.status_key_for_tool("SomethingNew"), "work");
}

#[test]
fn test_example_config_placeholder_or_bad_id_rejected_real_id_accepted() {
    assert!(Config::load(PathBuf::from(CONFIG_PATH).as_path()).is_err());
    let mut object = example();
    object["clientId"] = json!(REAL_ID);
    assert_eq!(load_value(&object).unwrap().client_id, REAL_ID);
    object["clientId"] = json!("12345678901234567x");
    assert!(load_value(&object).is_err());
}

#[test]
fn test_config_russian_without_few_form_rejected_with_few_accepted() {
    let mut object = example();
    object["clientId"] = json!(REAL_ID);
    object["texts"]["language"] = json!("ru");
    assert!(load_value(&object).is_err());
    object["texts"]["sessions"] = json!({ "one": "{n} сессия", "few": "{n} сессии", "many": "{n} сессий" });
    object["texts"]["tokens"] = json!({ "one": "{n} токен", "few": "{n} токена", "many": "{n} токенов" });
    assert_eq!(load_value(&object).unwrap().texts.language, TextLanguage::Ru);
}

#[test]
fn test_config_byte_order_mark_and_unknown_keys_accepted() {
    let mut object = example();
    object["clientId"] = json!(REAL_ID);
    object["claudeBundleId"] = json!("com.anthropic.claudefordesktop");
    let path = unique(".json");
    fs::write(&path, [b"\xEF\xBB\xBF".as_slice(), object.to_string().as_bytes()].concat()).unwrap();
    assert_eq!(Config::load(&path).unwrap().client_id, REAL_ID);
}

#[test]
fn test_plural_english_forms() {
    let forms = PluralText { one: "{n} session".to_owned(), few: None, many: "{n} sessions".to_owned() };
    let words: Vec<String> = [0, 1, 2, 11, 21].iter().map(|count| presence::plural(*count, &forms, TextLanguage::En)).collect();
    assert_eq!(words, ["0 sessions", "1 session", "2 sessions", "11 sessions", "21 sessions"]);
}

#[test]
fn test_plural_russian_forms() {
    let forms = PluralText {
        one: "{n} сессия".to_owned(),
        few: Some("{n} сессии".to_owned()),
        many: "{n} сессий".to_owned(),
    };
    let words: Vec<String> = [0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 111]
        .iter()
        .map(|count| presence::plural(*count, &forms, TextLanguage::Ru))
        .collect();
    assert_eq!(
        words,
        [
            "0 сессий", "1 сессия", "2 сессии", "4 сессии", "5 сессий", "11 сессий", "12 сессий", "14 сессий",
            "21 сессия", "22 сессии", "25 сессий", "111 сессий",
        ]
    );
}

#[test]
fn test_tokens_english_short_forms() {
    let texts = config().texts;
    assert_eq!(presence::tokens(0, &texts), "0 tokens today");
    assert_eq!(presence::tokens(1, &texts), "1 token today");
    assert_eq!(presence::tokens(532, &texts), "532 tokens today");
    assert_eq!(presence::tokens(12_400, &texts), "12.4K tokens today");
    assert_eq!(presence::tokens(250_000, &texts), "250K tokens today");
    assert_eq!(presence::tokens(999_950, &texts), "1M tokens today");
    assert_eq!(presence::tokens(2_140_000_000, &texts), "2.1B tokens today");
    assert_eq!(presence::tokens(1_500_000_000_000, &texts), "1,500B tokens today");
}

#[test]
fn test_tokens_russian_short_forms() {
    let texts = russian_texts();
    assert_eq!(presence::tokens(0, &texts), "0 токенов сегодня");
    assert_eq!(presence::tokens(1, &texts), "1 токен сегодня");
    assert_eq!(presence::tokens(532, &texts), "532 токена сегодня");
    assert_eq!(presence::tokens(12_400, &texts), "12,4 тыс. токенов сегодня");
    assert_eq!(presence::tokens(250_000, &texts), "250 тыс. токенов сегодня");
    assert_eq!(presence::tokens(999_950, &texts), "1 млн токенов сегодня");
    assert_eq!(presence::tokens(1_000_000, &texts), "1 млн токенов сегодня");
    assert_eq!(presence::tokens(2_140_000_000, &texts), "2,1 млрд токенов сегодня");
}

#[test]
fn test_payload_rotates_lines_and_hides_folder_paths() {
    let config = config();
    let snapshot = Snapshot {
        status_key: "code".to_owned(),
        model: Some("Opus 5.5".to_owned()),
        site: config.site_for_cwd(Some(&format!("{}/secret", site_root()))).cloned(),
        sessions: 3,
        tokens: 2_140_000_000,
        since: Some(now()),
        last_event: Some(now()),
    };
    let states: Vec<String> = (0..5).filter_map(|frame| presence::payload(&snapshot, &config, frame)).map(|payload| payload.state).collect();
    assert_eq!(states, ["Opus 5.5", "3 active sessions", "2.1B tokens today", "example.com", "Opus 5.5"]);
    let payload = presence::payload(&snapshot, &config, 0).unwrap();
    assert_eq!(payload.details, "Writing code");
    assert!(payload.large_image.ends_with("/assets/building.gif"));
    let activity = presence::activity_json(&payload);
    let text = activity.to_string();
    assert!(!text.contains("Developer"));
    assert!(!text.contains("secret"));
    assert_eq!(activity["name"], "Claude Code");
    assert_eq!(activity["buttons"][0]["url"], "https://example.com");
    assert_eq!(activity["timestamps"]["start"], json!((now() * 1000.0) as i64));
}

#[test]
fn test_payload_no_site_no_button() {
    let config = config();
    let snapshot = Snapshot {
        status_key: "idle".to_owned(),
        model: None,
        site: None,
        sessions: 0,
        tokens: 7,
        since: None,
        last_event: None,
    };
    let payload = presence::payload(&snapshot, &config, 3).unwrap();
    assert_eq!(payload.state, "7 tokens today");
    assert_eq!(payload.large_text, "Claude Code");
    let activity = presence::activity_json(&payload);
    assert!(activity.get("buttons").is_none());
    assert!(activity.get("timestamps").is_none());
}

#[test]
fn test_ipc_frame_round_trip_partial_corrupt() {
    let encoded = ipc::encode(1, br#"{"a":1}"#);
    let mut buffer = [encoded.as_slice(), &encoded[..5]].concat();
    let frames = ipc::decode(&mut buffer).unwrap();
    assert_eq!(frames, [ipc::Frame { op: 1, payload: br#"{"a":1}"#.to_vec() }]);
    assert_eq!(buffer.len(), 5);
    let mut corrupt = [&ipc::encode(1, b"")[..4], &[0xFF, 0xFF, 0xFF, 0x7F]].concat();
    assert!(ipc::decode(&mut corrupt).is_none());
}

#[test]
fn test_store_save_load_round_trip_and_appends_seen() {
    let directory = unique("-store");
    let store = Store::new(directory.clone());
    let mut files = HashMap::new();
    let mut saved_file = FileState::new(false, now());
    saved_file.offset = 9;
    saved_file.activity = Some(Activity::Tool("Edit".to_owned()));
    files.insert(r"C:\p".to_owned(), saved_file);
    let saved = TrackerState { day: "2026-11-26".to_owned(), tokens: 42, minutes: BTreeSet::from([7]), files };
    store.save(&saved, &["a".to_owned(), "b".to_owned()]).unwrap();
    store.save(&saved, &["c".to_owned()]).unwrap();
    let (loaded, seen) = store.load();
    assert_eq!(loaded, Some(saved));
    assert_eq!(seen, HashSet::from(["a".to_owned(), "b".to_owned(), "c".to_owned()]));
    let next = TrackerState { day: "2026-11-27".to_owned(), tokens: 0, minutes: BTreeSet::new(), files: HashMap::new() };
    store.save(&next, &["d".to_owned()]).unwrap();
    assert_eq!(store.load().1, HashSet::from(["d".to_owned()]));
    assert!(!directory.join("seen-2026-11-26.txt").exists());
}

#[test]
fn test_payload_site_and_github_button_site_first() {
    let config = config_with_buttons(Some(json!([github_button()]))).unwrap();
    let snapshot = snapshot("code", Some("Opus 5.5"), Some(site_root()), 1, 5);
    let activity = presence::activity_json(&presence::payload(&snapshot, &config, 0).unwrap());
    assert_eq!(activity["buttons"], json!([{ "label": "example.com", "url": "https://example.com" }, github_button()]));
}

#[test]
fn test_payload_no_site_github_button_only() {
    let config = config_with_buttons(Some(json!([github_button()]))).unwrap();
    let snapshot = snapshot("idle", None, None, 0, 7);
    let activity = presence::activity_json(&presence::payload(&snapshot, &config, 0).unwrap());
    assert_eq!(activity["buttons"], json!([github_button()]));
}

#[test]
fn test_payload_site_and_two_buttons_capped_at_two() {
    let config = config_with_buttons(Some(json!([github_button(), { "label": "Blog", "url": "https://blog.example.com" }]))).unwrap();
    let snapshot = snapshot("code", None, Some(site_root()), 1, 5);
    let payload = presence::payload(&snapshot, &config, 0).unwrap();
    let labels: Vec<&str> = payload.buttons.iter().map(|button| button.label.as_str()).collect();
    assert_eq!(labels, ["example.com", "GitHub"]);
}

#[test]
fn test_config_without_buttons_key_loads_without_buttons() {
    let config = config_with_buttons(None).unwrap();
    assert_eq!(config.buttons, None);
    let snapshot = snapshot("idle", None, None, 0, 7);
    assert!(presence::activity_json(&presence::payload(&snapshot, &config, 0).unwrap()).get("buttons").is_none());
}

#[test]
fn test_config_bad_buttons_rejected() {
    let bad = [
        json!([{ "label": "", "url": "https://example.com" }]),
        json!([{ "label": "a".repeat(33), "url": "https://example.com" }]),
        json!([{ "label": "x", "url": "ftp://example.com" }]),
        json!([{ "label": "x", "url": "github.com/example" }]),
        json!([{ "label": "x", "url": format!("https://example.com/{}", "a".repeat(512)) }]),
        json!([github_button(), github_button(), github_button()]),
    ];
    for buttons in bad {
        assert!(config_with_buttons(Some(buttons.clone())).is_err(), "{buttons}");
    }
    let good = config_with_buttons(Some(json!([{ "label": "a".repeat(32), "url": "https://example.com" }]))).unwrap();
    assert_eq!(good.buttons.map(|buttons| buttons.len()), Some(1));
}

#[test]
fn test_with_client_id_example_placeholder_replaced_rest_kept() {
    let text = fs::read_to_string(CONFIG_PATH).unwrap();
    let updated = with_client_id(&text, REAL_ID).unwrap();
    let config = Config::from_json(updated.as_bytes()).unwrap();
    assert!(config.validate().is_ok());
    assert_eq!(config.client_id, REAL_ID);
    assert_eq!(with_client_id(&updated, REAL_ID).as_deref(), Some(updated.as_str()));
    assert_eq!(updated.replace(REAL_ID, ""), text.replace("YOUR_DISCORD_APPLICATION_ID", ""));
    assert_eq!(with_client_id("{\"other\": 1}", REAL_ID), None);
    assert_eq!(with_client_id("{\"clientId\": 5}", REAL_ID), None);
}

#[test]
fn test_time_fixed_offset_day_boundaries() {
    let calendar = FixedOffset(OFFSET);
    assert_eq!(time::day_key(now(), &calendar), "2026-11-26");
    assert_eq!(time::day_key(transcript::parse_timestamp("2026-11-25T22:30:00Z").unwrap(), &calendar), "2026-11-26");
    assert_eq!(time::day_key(transcript::parse_timestamp("2026-11-25T21:30:00Z").unwrap(), &calendar), "2026-11-25");
    assert_eq!(Some(time::start_of_day(now(), &calendar)), transcript::parse_timestamp("2026-11-25T22:00:00Z"));
    assert_eq!(time::iso(now()), NOW_TEXT);
    for days in (-800_000..800_000).step_by(997) {
        let (year, month, day) = time::civil_from_days(days);
        assert_eq!(time::days_from_civil(year, month, day), days);
    }
}
