use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_FILE_NOT_FOUND, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_MORE_DATA, FALSE, GENERIC_READ,
    GENERIC_WRITE, HANDLE, TRUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, OPEN_EXISTING};
use windows_sys::Win32::System::Threading::WaitForSingleObject;
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::log;
use crate::win::{self, Handle};

pub const PIPE_PREFIX: &str = r"\\.\pipe\discord-ipc-";
pub const PIPE_COUNT: usize = 10;
pub const HEADER_SIZE: usize = 8;
pub const MAX_PAYLOAD: usize = 1 << 20;
pub const REFUSED_RETRY: Duration = Duration::from_secs(60);
pub const MISSING_RETRY: Duration = Duration::from_secs(5);
const RPC_VERSION: u32 = 1;
const READ_SIZE: usize = 16 << 10;
const SEND_TIMEOUT_MS: u32 = 2_000;
const READY_EVENT: &str = "READY";
const ERROR_EVENT: &str = "ERROR";
const SET_ACTIVITY_COMMAND: &str = "SET_ACTIVITY";

pub mod op {
    pub const HANDSHAKE: u32 = 0;
    pub const FRAME: u32 = 1;
    pub const CLOSE: u32 = 2;
    pub const PING: u32 = 3;
    pub const PONG: u32 = 4;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub op: u32,
    pub payload: Vec<u8>,
}

pub fn encode(op: u32, payload: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(HEADER_SIZE + payload.len());
    data.extend_from_slice(&op.to_le_bytes());
    data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    data.extend_from_slice(payload);
    data
}

pub fn decode(buffer: &mut Vec<u8>) -> Option<Vec<Frame>> {
    let mut frames = Vec::new();
    let mut position = 0;
    while buffer.len() - position >= HEADER_SIZE {
        let header = &buffer[position..position + HEADER_SIZE];
        let op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if length > MAX_PAYLOAD {
            return None;
        }
        let end = position + HEADER_SIZE + length;
        if buffer.len() < end {
            break;
        }
        frames.push(Frame { op, payload: buffer[position + HEADER_SIZE..end].to_vec() });
        position = end;
    }
    buffer.drain(..position);
    Some(frames)
}

struct ReadSlot {
    overlapped: OVERLAPPED,
    buffer: [u8; READ_SIZE],
}

pub struct Pipe {
    slot: Box<ReadSlot>,
    reading: bool,
    read_event: Handle,
    write_event: Handle,
    handle: Handle,
}

impl Pipe {
    fn open(path: &str) -> Result<Pipe, u32> {
        let wide_path = win::wide(path);
        let raw = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        let handle = Handle::new(raw).ok_or_else(|| unsafe { GetLastError() })?;
        let read_event = win::event(true, None).ok_or(0u32)?;
        let write_event = win::event(true, None).ok_or(0u32)?;
        let slot = Box::new(ReadSlot { overlapped: unsafe { zeroed() }, buffer: [0; READ_SIZE] });
        Ok(Pipe { slot, reading: false, read_event, write_event, handle })
    }

    fn start_read(&mut self) -> bool {
        if self.reading {
            return true;
        }
        self.slot.overlapped = unsafe { zeroed() };
        self.slot.overlapped.hEvent = self.read_event.raw();
        let started = unsafe {
            ReadFile(
                self.handle.raw(),
                self.slot.buffer.as_mut_ptr(),
                READ_SIZE as u32,
                null_mut(),
                &mut self.slot.overlapped,
            )
        };
        if started == 0 && unsafe { GetLastError() } != ERROR_IO_PENDING {
            return false;
        }
        self.reading = true;
        true
    }

    fn finish_read(&mut self) -> Option<&[u8]> {
        if !self.reading {
            return Some(&[]);
        }
        let mut count = 0u32;
        let done = unsafe { GetOverlappedResult(self.handle.raw(), &self.slot.overlapped, &mut count, FALSE) };
        if done == 0 {
            match unsafe { GetLastError() } {
                ERROR_IO_INCOMPLETE => return Some(&[]),
                ERROR_MORE_DATA => {}
                _ => {
                    self.reading = false;
                    return None;
                }
            }
        }
        self.reading = false;
        Some(&self.slot.buffer[..count as usize])
    }

    fn write(&mut self, data: &[u8]) -> bool {
        let mut overlapped: OVERLAPPED = unsafe { zeroed() };
        overlapped.hEvent = self.write_event.raw();
        let started =
            unsafe { WriteFile(self.handle.raw(), data.as_ptr(), data.len() as u32, null_mut(), &mut overlapped) };
        if started == 0 && unsafe { GetLastError() } != ERROR_IO_PENDING {
            return false;
        }
        let mut written = 0u32;
        if unsafe { WaitForSingleObject(self.write_event.raw(), SEND_TIMEOUT_MS) } != WAIT_OBJECT_0 {
            unsafe {
                CancelIoEx(self.handle.raw(), &overlapped);
                GetOverlappedResult(self.handle.raw(), &overlapped, &mut written, TRUE);
            }
            return false;
        }
        let done = unsafe { GetOverlappedResult(self.handle.raw(), &overlapped, &mut written, FALSE) };
        done != 0 && written as usize == data.len()
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        if self.reading {
            let mut count = 0u32;
            unsafe {
                CancelIoEx(self.handle.raw(), &self.slot.overlapped);
                GetOverlappedResult(self.handle.raw(), &self.slot.overlapped, &mut count, TRUE);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt {
    Connected,
    Waiting,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Nothing,
    Ready,
    Lost,
}

pub struct Discord {
    client_id: String,
    prefix: String,
    pipe: Option<Pipe>,
    buffer: Vec<u8>,
    ready: bool,
    retry_at: Option<Instant>,
    nonce: u64,
}

impl Discord {
    pub fn new(client_id: &str, prefix: &str) -> Discord {
        Discord {
            client_id: client_id.to_owned(),
            prefix: prefix.to_owned(),
            pipe: None,
            buffer: Vec::new(),
            ready: false,
            retry_at: None,
            nonce: 0,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn is_connected(&self) -> bool {
        self.pipe.is_some()
    }

    pub fn wait_handle(&self) -> Option<HANDLE> {
        self.pipe.as_ref().map(|pipe| pipe.read_event.raw())
    }

    pub fn connect_due(&self, now: Instant) -> bool {
        self.pipe.is_none() && self.retry_at.map_or(true, |at| now >= at)
    }

    pub fn retry_at(&self) -> Option<Instant> {
        if self.pipe.is_some() {
            None
        } else {
            self.retry_at
        }
    }

    pub fn try_connect(&mut self, now: Instant) -> Attempt {
        let mut found = false;
        for index in 0..PIPE_COUNT {
            match Pipe::open(&format!("{}{index}", self.prefix)) {
                Ok(pipe) => {
                    self.pipe = Some(pipe);
                    self.buffer.clear();
                    self.retry_at = None;
                    let hello = json!({ "v": RPC_VERSION, "client_id": self.client_id });
                    if !self.send(op::HANDSHAKE, &hello, now) {
                        return Attempt::Waiting;
                    }
                    if !self.pipe.as_mut().is_some_and(Pipe::start_read) {
                        self.disconnect("discord: read failed", MISSING_RETRY, now);
                        return Attempt::Waiting;
                    }
                    return Attempt::Connected;
                }
                Err(ERROR_FILE_NOT_FOUND) => {}
                Err(_) => found = true,
            }
        }
        self.retry_at = Some(now + MISSING_RETRY);
        if found {
            Attempt::Waiting
        } else {
            Attempt::Missing
        }
    }

    pub fn on_signal(&mut self, now: Instant) -> Change {
        let Some(pipe) = self.pipe.as_mut() else { return Change::Nothing };
        match pipe.finish_read() {
            Some(bytes) => self.buffer.extend_from_slice(bytes),
            None => return self.disconnect("discord: connection closed", MISSING_RETRY, now),
        }
        let Some(frames) = decode(&mut self.buffer) else {
            return self.disconnect("discord: bad frame", REFUSED_RETRY, now);
        };
        let mut change = Change::Nothing;
        for frame in frames {
            match self.handle(frame, now) {
                Change::Nothing => {}
                Change::Ready => change = Change::Ready,
                Change::Lost => return Change::Lost,
            }
        }
        if !self.pipe.as_mut().is_some_and(Pipe::start_read) {
            return self.disconnect("discord: read failed", MISSING_RETRY, now);
        }
        change
    }

    pub fn set_activity(&mut self, activity: Option<Value>, now: Instant) -> bool {
        if !self.ready {
            return false;
        }
        let mut args = json!({ "pid": std::process::id() });
        if let Some(activity) = activity {
            args["activity"] = activity;
        }
        self.nonce += 1;
        let message = json!({ "cmd": SET_ACTIVITY_COMMAND, "args": args, "nonce": self.nonce.to_string() });
        self.send(op::FRAME, &message, now)
    }

    fn handle(&mut self, frame: Frame, now: Instant) -> Change {
        let message: Value = serde_json::from_slice(&frame.payload).unwrap_or(Value::Null);
        match frame.op {
            op::FRAME => {
                let event = message["evt"].as_str();
                if event == Some(READY_EVENT) {
                    self.ready = true;
                    log::report("discord: ready");
                    return Change::Ready;
                }
                if event == Some(ERROR_EVENT) {
                    log::report(&format!("discord: error {}", message["data"]["message"].as_str().unwrap_or_default()));
                } else if message["cmd"].as_str() == Some(SET_ACTIVITY_COMMAND) {
                    log::report("discord: activity accepted");
                }
                Change::Nothing
            }
            op::PING => {
                let pong = encode(op::PONG, &frame.payload);
                if self.pipe.as_mut().is_some_and(|pipe| pipe.write(&pong)) {
                    Change::Nothing
                } else {
                    self.disconnect("discord: write failed", MISSING_RETRY, now)
                }
            }
            op::CLOSE => {
                let reason = format!("discord: refused {}", message["message"].as_str().unwrap_or_default());
                self.disconnect(&reason, REFUSED_RETRY, now)
            }
            _ => Change::Nothing,
        }
    }

    fn send(&mut self, operation: u32, message: &Value, now: Instant) -> bool {
        let data = encode(operation, message.to_string().as_bytes());
        if self.pipe.as_mut().is_some_and(|pipe| pipe.write(&data)) {
            return true;
        }
        self.disconnect("discord: write failed", MISSING_RETRY, now);
        false
    }

    fn disconnect(&mut self, reason: &str, retry: Duration, now: Instant) -> Change {
        log::report(reason);
        self.pipe = None;
        self.buffer = Vec::new();
        self.ready = false;
        self.retry_at = Some(now + retry);
        Change::Lost
    }
}
