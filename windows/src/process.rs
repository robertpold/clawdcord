use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::FALSE;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

use crate::win::Handle;

pub fn find(name: &str) -> Option<Handle> {
    let snapshot = Handle::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut more = unsafe { Process32FirstW(snapshot.raw(), &mut entry) } != 0;
    while more {
        let length = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
        if String::from_utf16_lossy(&entry.szExeFile[..length]).eq_ignore_ascii_case(name) {
            if let Some(process) = Handle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, FALSE, entry.th32ProcessID) }) {
                return Some(process);
            }
        }
        more = unsafe { Process32NextW(snapshot.raw(), &mut entry) } != 0;
    }
    None
}
