use std::fs;
use std::mem::zeroed;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::UNIX_EPOCH;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, FALSE, HANDLE, TRUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::win::{self, Handle};

pub const TRANSCRIPT_EXTENSION: &str = "jsonl";
const TRANSCRIPT_SUFFIX: &str = ".jsonl";
const SEPARATOR: char = '\\';
const NOTIFY_SIZE: usize = 32 << 10;
const NOTIFY_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
const RECORD_HEADER: usize = 12;
const NAME_UNIT: usize = 2;

#[repr(C, align(8))]
struct NotifySlot {
    overlapped: OVERLAPPED,
    buffer: [u8; NOTIFY_SIZE],
}

pub struct Changes {
    pub paths: Vec<String>,
    pub overflow: bool,
}

pub struct Watcher {
    slot: Box<NotifySlot>,
    pending: bool,
    root: String,
    event: Handle,
    directory: Handle,
}

impl Watcher {
    pub fn open(root: &str) -> Option<Watcher> {
        let wide_root = win::wide(root);
        let raw = unsafe {
            CreateFileW(
                wide_root.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        let directory = Handle::new(raw)?;
        let event = win::event(true, None)?;
        let slot = Box::new(NotifySlot { overlapped: unsafe { zeroed() }, buffer: [0; NOTIFY_SIZE] });
        let mut watcher = Watcher {
            slot,
            pending: false,
            root: root.trim_end_matches(SEPARATOR).to_owned(),
            event,
            directory,
        };
        watcher.arm().then_some(watcher)
    }

    pub fn wait_handle(&self) -> HANDLE {
        self.event.raw()
    }

    fn arm(&mut self) -> bool {
        self.slot.overlapped = unsafe { zeroed() };
        self.slot.overlapped.hEvent = self.event.raw();
        let started = unsafe {
            ReadDirectoryChangesW(
                self.directory.raw(),
                self.slot.buffer.as_mut_ptr().cast(),
                NOTIFY_SIZE as u32,
                TRUE,
                NOTIFY_FILTER,
                null_mut(),
                &mut self.slot.overlapped,
                None,
            )
        };
        self.pending = started != 0 || unsafe { GetLastError() } == ERROR_IO_PENDING;
        self.pending
    }

    pub fn collect(&mut self) -> Option<Changes> {
        let mut size = 0u32;
        let done = unsafe { GetOverlappedResult(self.directory.raw(), &self.slot.overlapped, &mut size, FALSE) };
        if done == 0 {
            if unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
                return Some(Changes { paths: Vec::new(), overflow: false });
            }
            self.pending = false;
            return None;
        }
        self.pending = false;
        let changes = Changes { paths: self.parse(size as usize), overflow: size == 0 };
        self.arm().then_some(changes)
    }

    fn parse(&self, size: usize) -> Vec<String> {
        let bytes = &self.slot.buffer[..size.min(NOTIFY_SIZE)];
        let mut paths = Vec::new();
        let mut position = 0;
        while position + RECORD_HEADER <= bytes.len() {
            let field = |offset: usize| {
                let start = position + offset;
                u32::from_le_bytes([bytes[start], bytes[start + 1], bytes[start + 2], bytes[start + 3]]) as usize
            };
            let next = field(0);
            let name_length = field(8);
            let name_start = position + RECORD_HEADER;
            let name_end = name_start + name_length;
            if name_end > bytes.len() {
                break;
            }
            let units: Vec<u16> = bytes[name_start..name_end]
                .chunks_exact(NAME_UNIT)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let name = String::from_utf16_lossy(&units);
            if name.ends_with(TRANSCRIPT_SUFFIX) {
                paths.push(format!("{}{SEPARATOR}{name}", self.root));
            }
            if next == 0 {
                break;
            }
            position += next;
        }
        paths
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if self.pending {
            let mut size = 0u32;
            unsafe {
                CancelIoEx(self.directory.raw(), &self.slot.overlapped);
                GetOverlappedResult(self.directory.raw(), &self.slot.overlapped, &mut size, TRUE);
            }
        }
    }
}

pub fn transcripts(root: &Path, since: f64) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != TRANSCRIPT_EXTENSION) {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0.0, |elapsed| elapsed.as_secs_f64());
            if modified >= since {
                found.push(path.to_string_lossy().into_owned());
            }
        }
    }
    found
}
