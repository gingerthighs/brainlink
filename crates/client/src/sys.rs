//! The few things that differ between Windows and Linux.

use std::process::{Command, Stdio};

/// Process ids of the parent, its parent and so on.
pub fn ancestors() -> Vec<u32> {
    let parents = parent_lookup();
    let mut out = Vec::new();
    let mut pid = std::process::id();
    while let Some(parent) = parents(pid) {
        if parent <= 1 || parent == pid || out.contains(&parent) || out.len() == 16 {
            break;
        }
        out.push(parent);
        pid = parent;
    }
    out
}

#[cfg(windows)]
fn parent_lookup() -> impl Fn(u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    let mut map = std::collections::HashMap::new();
    // SAFETY: plain snapshot walk. The struct is zeroed, its size is set as the
    // API demands, and the handle is closed once.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot != INVALID_HANDLE_VALUE {
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry);
            while more != 0 {
                map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
                more = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
    }
    move |pid| map.get(&pid).copied()
}

#[cfg(not(windows))]
fn parent_lookup() -> impl Fn(u32) -> Option<u32> {
    |pid| {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name may contain spaces and brackets, so start after the last ')'.
        stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
    }
}

/// Stops console programs from flashing a window.
pub fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Starts the background service so that it outlives this process.
pub fn spawn_service() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let command = || {
        let mut cmd = Command::new(&exe);
        cmd.arg("service").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        cmd.current_dir(brainlink_proto::ipc::user_home());
        cmd
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        keep_std_handles_private();
        // Leaving the job fails if the job forbids it. Then start inside it.
        if command().creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).spawn().is_err() {
            command().creation_flags(CREATE_NO_WINDOW).spawn()?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::process::CommandExt;
        command().process_group(0).spawn().map(|_| ())
    }
}

/// Our own stdin/stdout are pipes of the agent. If the service inherited them,
/// the agent would wait for the end of a hook for as long as the service runs.
#[cfg(windows)]
fn keep_std_handles_private() {
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::*;
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: only changes a flag of handles this process owns. An invalid
        // handle makes the call fail, which is fine.
        unsafe { SetHandleInformation(GetStdHandle(id), HANDLE_FLAG_INHERIT, 0) };
    }
}

/// When a process started, in a unit of the system. Together with the number
/// this is unique, because the number alone is used again later.
#[cfg(windows)]
pub fn started(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::*;
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [created, ended, kernel, user] = &mut times;
    // SAFETY: the four structs outlive the call, and the handle is checked
    // before use and closed once.
    let ok = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = GetProcessTimes(process, created, ended, kernel, user);
        CloseHandle(process);
        ok
    };
    (ok != 0).then(|| u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

#[cfg(not(windows))]
pub fn started(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name in brackets may contain spaces. What follows starts with field 3.
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(test)]
#[test]
fn a_process_keeps_its_start() {
    let me = started(std::process::id());
    assert!(me.is_some_and(|at| at > 0) && me == started(std::process::id()));
    assert_eq!(started(u32::MAX - 1), None);
}

/// Path of the program that runs as `pid`.
#[cfg(windows)]
pub fn program(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::*;
    // SAFETY: the buffer and its length belong together, and the handle is
    // checked before use and closed once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len);
        CloseHandle(process);
        (ok != 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

#[cfg(not(windows))]
pub fn program(pid: u32) -> Option<String> {
    Some(std::fs::read_link(format!("/proc/{pid}/exe")).ok()?.to_str()?.to_string())
}
