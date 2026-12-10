use std::ffi::{c_void, OsStr, OsString};
use std::io;
use std::mem::zeroed;
use std::path::Path;
use std::iter::once;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, FALSE, HANDLE, INVALID_HANDLE_VALUE, TRUE,
};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, CreateProcessW, GetCurrentProcess, OpenEventW, OpenMutexW, ProcessPowerThrottling, SetEvent,
    SetPriorityClass, SetProcessInformation, SetProcessWorkingSetSize, EVENT_MODIFY_STATE, IDLE_PRIORITY_CLASS,
    PROCESS_MODE_BACKGROUND_BEGIN, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_INFORMATION, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE, STARTUPINFOW,
    SYNCHRONIZATION_SYNCHRONIZE,
};

const EFFICIENCY_MASK: u32 =
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
const TRIM_ALL: usize = usize::MAX;

static CONSOLE_STOP: AtomicUsize = AtomicUsize::new(0);

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(once(0)).collect()
}

pub struct Handle(HANDLE);

impl Handle {
    pub fn new(raw: HANDLE) -> Option<Handle> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Handle(raw))
        }
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn event(manual_reset: bool, name: Option<&str>) -> Option<Handle> {
    let wide_name = name.map(wide);
    let name_pointer = wide_name.as_ref().map_or(null(), |text| text.as_ptr());
    let reset = if manual_reset { TRUE } else { FALSE };
    Handle::new(unsafe { CreateEventW(null(), reset, FALSE, name_pointer) })
}

pub fn single_instance(name: &str) -> Option<Handle> {
    let wide_name = wide(name);
    let handle = Handle::new(unsafe { CreateMutexW(null(), FALSE, wide_name.as_ptr()) })?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return None;
    }
    Some(handle)
}

pub fn instance_exists(name: &str) -> bool {
    let wide_name = wide(name);
    Handle::new(unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, FALSE, wide_name.as_ptr()) }).is_some()
}

pub fn signal(name: &str) -> bool {
    let wide_name = wide(name);
    match Handle::new(unsafe { OpenEventW(EVENT_MODIFY_STATE, FALSE, wide_name.as_ptr()) }) {
        Some(event) => unsafe { SetEvent(event.raw()) != 0 },
        None => false,
    }
}

unsafe extern "system" fn console_stop(_kind: u32) -> BOOL {
    let raw = CONSOLE_STOP.load(Ordering::SeqCst);
    if raw == 0 {
        return FALSE;
    }
    SetEvent(raw as HANDLE);
    TRUE
}

pub fn stop_on_console_close(stop: &Handle) {
    CONSOLE_STOP.store(stop.raw() as usize, Ordering::SeqCst);
    unsafe { SetConsoleCtrlHandler(Some(console_stop), TRUE) };
}

pub fn run_efficiently() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: EFFICIENCY_MASK,
        StateMask: EFFICIENCY_MASK,
    };
    unsafe {
        let process = GetCurrentProcess();
        SetPriorityClass(process, IDLE_PRIORITY_CLASS);
        SetPriorityClass(process, PROCESS_MODE_BACKGROUND_BEGIN);
        SetProcessInformation(
            process,
            ProcessPowerThrottling,
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast::<c_void>(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

pub fn trim_memory() {
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), TRIM_ALL, TRIM_ALL) };
}

pub fn spawn_detached(program: &Path, arguments: &str, directory: &Path, flags: u32) -> io::Result<()> {
    let mut line = OsString::from("\"");
    line.push(program);
    line.push("\" ");
    line.push(arguments);
    let mut line = wide(line);
    let directory = wide(directory);
    let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..unsafe { zeroed() } };
    let mut process: PROCESS_INFORMATION = unsafe { zeroed() };
    let created = unsafe {
        CreateProcessW(
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            FALSE,
            flags,
            null(),
            directory.as_ptr(),
            &startup,
            &mut process,
        )
    };
    if created == FALSE {
        return Err(io::Error::last_os_error());
    }
    drop(Handle::new(process.hThread));
    drop(Handle::new(process.hProcess));
    Ok(())
}
