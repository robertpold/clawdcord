use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, TRUE, WAIT_OBJECT_0};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, CreatePipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows_sys::Win32::System::Threading::{WaitForSingleObject, DETACHED_PROCESS};

use clawdcord::ipc::{self, op, Attempt, Change, Discord, Frame};
use clawdcord::watch::{self, Watcher};
use clawdcord::{process, win};

const CLIENT_ID: &str = "1234567890123456789";
const WAIT_MS: u32 = 5_000;
const PIPE_BUFFER: u32 = 4_096;
const STEPS: usize = 50;
const DAY: Duration = Duration::from_secs(86_400);
const LONG_CHILD_ARGUMENTS: &str = "-n 4 127.0.0.1";
const PIPE_CLOSE_LIMIT: Duration = Duration::from_secs(1);

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn unique(name: &str) -> String {
    format!("clawdcord-{name}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst))
}

fn read_frame(pipe: &mut File) -> Frame {
    let mut header = [0u8; ipc::HEADER_SIZE];
    pipe.read_exact(&mut header).unwrap();
    let operation = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let mut payload = vec![0u8; length];
    pipe.read_exact(&mut payload).unwrap();
    Frame { op: operation, payload }
}

fn send_frame(pipe: &mut File, operation: u32, message: &Value) {
    pipe.write_all(&ipc::encode(operation, message.to_string().as_bytes())).unwrap();
}

fn pump(discord: &mut Discord) -> Change {
    for _ in 0..STEPS {
        let Some(handle) = discord.wait_handle() else { return Change::Lost };
        assert_eq!(unsafe { WaitForSingleObject(handle, WAIT_MS) }, WAIT_OBJECT_0, "no data from the fake Discord");
        let change = discord.on_signal(Instant::now());
        if change != Change::Nothing {
            return change;
        }
    }
    Change::Nothing
}

fn fake_discord(prefix: &str) -> File {
    let name = win::wide(format!("{prefix}0"));
    let raw = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            1,
            PIPE_BUFFER,
            PIPE_BUFFER,
            0,
            null(),
        )
    };
    assert_ne!(raw, INVALID_HANDLE_VALUE, "cannot create the fake Discord pipe");
    unsafe { File::from_raw_handle(raw) }
}

#[test]
fn test_discord_fake_pipe_handshake_activity_ping_close() {
    let prefix = format!(r"\\.\pipe\{}-", unique("discord"));
    let mut server = fake_discord(&prefix);
    let mut discord = Discord::new(CLIENT_ID, &prefix);
    assert_eq!(discord.try_connect(Instant::now()), Attempt::Connected);
    let peer = thread::spawn(move || {
        unsafe { ConnectNamedPipe(server.as_raw_handle() as HANDLE, null_mut()) };
        let hello = read_frame(&mut server);
        assert_eq!(hello.op, op::HANDSHAKE);
        let hello: Value = serde_json::from_slice(&hello.payload).unwrap();
        assert_eq!(hello["client_id"], CLIENT_ID);
        assert_eq!(hello["v"], 1);
        send_frame(&mut server, op::FRAME, &json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1 } }));
        let request = read_frame(&mut server);
        assert_eq!(request.op, op::FRAME);
        let request: Value = serde_json::from_slice(&request.payload).unwrap();
        assert_eq!(request["cmd"], "SET_ACTIVITY");
        assert_eq!(request["args"]["pid"], std::process::id());
        assert_eq!(request["args"]["activity"]["details"], "Writing code");
        send_frame(&mut server, op::FRAME, &json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": request["nonce"] }));
        send_frame(&mut server, op::PING, &json!({ "t": 7 }));
        let pong = read_frame(&mut server);
        assert_eq!(pong.op, op::PONG);
        assert_eq!(serde_json::from_slice::<Value>(&pong.payload).unwrap(), json!({ "t": 7 }));
    });
    assert!(!discord.is_ready());
    assert!(!discord.set_activity(Some(json!({ "details": "too early" })), Instant::now()));
    assert_eq!(pump(&mut discord), Change::Ready);
    assert!(discord.is_ready());
    assert!(discord.set_activity(Some(json!({ "details": "Writing code" })), Instant::now()));
    assert_eq!(pump(&mut discord), Change::Lost);
    peer.join().unwrap();
    assert!(!discord.is_ready());
    assert!(!discord.is_connected());
    assert!(discord.retry_at().is_some_and(|at| at > Instant::now()));
}

#[test]
fn test_discord_close_frame_refused_waits_longer() {
    let prefix = format!(r"\\.\pipe\{}-", unique("refused"));
    let mut server = fake_discord(&prefix);
    let mut discord = Discord::new(CLIENT_ID, &prefix);
    let started = Instant::now();
    assert_eq!(discord.try_connect(started), Attempt::Connected);
    let peer = thread::spawn(move || {
        unsafe { ConnectNamedPipe(server.as_raw_handle() as HANDLE, null_mut()) };
        read_frame(&mut server);
        send_frame(&mut server, op::CLOSE, &json!({ "code": 4000, "message": "Invalid Client ID" }));
        thread::sleep(Duration::from_millis(200));
    });
    assert_eq!(pump(&mut discord), Change::Lost);
    peer.join().unwrap();
    assert!(discord.retry_at().is_some_and(|at| at >= started + ipc::REFUSED_RETRY));
}

#[test]
fn test_discord_no_pipe_missing() {
    let prefix = format!(r"\\.\pipe\{}-", unique("missing"));
    let mut discord = Discord::new(CLIENT_ID, &prefix);
    let now = Instant::now();
    assert!(discord.connect_due(now));
    assert_eq!(discord.try_connect(now), Attempt::Missing);
    assert!(!discord.is_connected());
    assert!(!discord.connect_due(now));
    assert!(discord.connect_due(now + ipc::MISSING_RETRY));
}

#[test]
fn test_watcher_new_transcript_reported() {
    let root = std::env::temp_dir().join(unique("watch"));
    fs::create_dir_all(root.join("project")).unwrap();
    let mut watcher = Watcher::open(&root.to_string_lossy()).unwrap();
    let transcript = root.join("project").join("session.jsonl");
    let other = root.join("project").join("notes.txt");
    fs::write(&other, "x").unwrap();
    fs::write(&transcript, "{}\n").unwrap();
    let expected = transcript.to_string_lossy().into_owned();
    let mut seen = Vec::new();
    for _ in 0..STEPS {
        if seen.contains(&expected) {
            break;
        }
        assert_eq!(unsafe { WaitForSingleObject(watcher.wait_handle(), WAIT_MS) }, WAIT_OBJECT_0, "no change reported");
        seen.extend(watcher.collect().unwrap().paths);
    }
    assert!(seen.contains(&expected), "{seen:?}");
    assert!(seen.iter().all(|path| path.ends_with(".jsonl")));
    drop(watcher);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn test_watcher_missing_folder_none() {
    assert!(Watcher::open(&std::env::temp_dir().join(unique("absent")).to_string_lossy()).is_none());
}

#[test]
fn test_transcripts_recent_jsonl_only() {
    let root = std::env::temp_dir().join(unique("walk"));
    let nested = root.join("project").join("session").join("subagents");
    fs::create_dir_all(&nested).unwrap();
    let fresh = root.join("project").join("fresh.jsonl");
    let agent = nested.join("agent-1.jsonl");
    let old = root.join("project").join("old.jsonl");
    fs::write(&fresh, "{}\n").unwrap();
    fs::write(&agent, "{}\n").unwrap();
    fs::write(root.join("project").join("notes.txt"), "x").unwrap();
    fs::write(&old, "{}\n").unwrap();
    File::options().write(true).open(&old).unwrap().set_modified(SystemTime::now() - DAY).unwrap();
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs_f64() - 3_600.0;
    let mut found = watch::transcripts(&root, since);
    found.sort();
    let mut expected: Vec<String> = [fresh, agent].iter().map(|path: &PathBuf| path.to_string_lossy().into_owned()).collect();
    expected.sort();
    assert_eq!(found, expected);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn test_process_find_self_found_unknown_none() {
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_string_lossy().to_uppercase();
    assert!(process::find(&name).is_some());
    assert!(process::find(&format!("{}.exe", unique("nothing"))).is_none());
}

#[test]
fn test_single_instance_second_refused_signal_reaches_event() {
    let name = format!(r"Local\{}", unique("instance"));
    let first = win::single_instance(&name).unwrap();
    assert!(win::single_instance(&name).is_none());
    assert!(win::instance_exists(&name));
    drop(first);
    assert!(!win::instance_exists(&name));
    let event_name = format!(r"Local\{}", unique("stop"));
    assert!(!win::signal(&event_name));
    let event = win::event(true, Some(&event_name)).unwrap();
    assert!(win::signal(&event_name));
    assert_eq!(unsafe { WaitForSingleObject(event.raw(), 0) }, WAIT_OBJECT_0);
}

#[test]
fn test_spawn_detached_child_inherits_no_caller_pipe() {
    let security = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: TRUE,
    };
    let (mut read, mut write) = (null_mut(), null_mut());
    assert_ne!(unsafe { CreatePipe(&mut read, &mut write, &security, 0) }, 0);
    let mut read = unsafe { File::from_raw_handle(read) };
    let ping = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("System32").join("PING.EXE");
    win::spawn_detached(&ping, LONG_CHILD_ARGUMENTS, &std::env::temp_dir(), DETACHED_PROCESS).unwrap();
    unsafe { CloseHandle(write) };
    let started = Instant::now();
    let mut rest = Vec::new();
    let _ = read.read_to_end(&mut rest);
    assert!(started.elapsed() < PIPE_CLOSE_LIMIT, "the child kept the pipe open for {:?}", started.elapsed());
}
