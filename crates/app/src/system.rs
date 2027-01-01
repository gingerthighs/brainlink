//! What single systems need before the window opens.

/// `updated`: the installer has just replaced this program.
pub fn prepare(updated: bool) {
    #[cfg(windows)]
    if updated {
        older::close();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = updated;
        let nvidia = std::path::Path::new("/proc/driver/nvidia/version").exists();
        if empty_on_x11(nvidia, |name| std::env::var(name).ok().filter(|v| !v.is_empty())) {
            // SAFETY: the program has just started, there is no other thread yet.
            unsafe { std::env::set_var(SHARE_MEMORY, "1") };
        }
    }
}

#[cfg(target_os = "linux")]
const SHARE_MEMORY: &str = "WEBKIT_DMABUF_RENDERER_FORCE_SHM";

/// With the driver of NVIDIA, WebKitGTK cannot share its picture with an X11
/// window on the graphics card, and the window stays empty: "Failed to create
/// GBM buffer". Through the main memory it works. `WEBKIT_DISABLE_DMABUF_RENDERER`
/// helps as well, but lets a page with view transitions crash (WebKit bug 324730).
#[cfg(target_os = "linux")]
fn empty_on_x11(nvidia: bool, env: impl Fn(&str) -> Option<String>) -> bool {
    // Whoever sets one of these knows better.
    let chosen = [SHARE_MEMORY, "WEBKIT_DISABLE_DMABUF_RENDERER", "WEBKIT_DISABLE_COMPOSITING_MODE"];
    if !nvidia || chosen.iter().any(|name| env(name).is_some()) {
        return false;
    }
    // GTK takes the first one of its list that works, and prefers Wayland.
    let wanted = env("GDK_BACKEND").unwrap_or_default();
    match wanted.split(',').next() {
        Some("x11") => true,
        _ => env("WAYLAND_DISPLAY").is_none(),
    }
}

/// An update replaces the program while its window is open. The old window
/// would stay, next to the new one.
#[cfg(windows)]
mod older {
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
        WaitForSingleObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    /// Asks the other windows of this installation to close, as a click on
    /// their X does, and waits until they have saved their place.
    pub fn close() {
        let Ok(me) = std::env::current_exe() else { return };
        let title: Vec<u16> = "BrainLink\0".encode_utf16().collect();
        let mut closing = Vec::new();
        let mut window: HWND = std::ptr::null_mut();
        loop {
            // SAFETY: the title ends with a zero. A window that is gone by now only makes the call fail.
            window = unsafe { FindWindowExW(std::ptr::null_mut(), window, std::ptr::null(), title.as_ptr()) };
            if window.is_null() {
                break;
            }
            // Others may have that title too, such as a folder in the Explorer.
            if let Some(process) = Process::of(window).filter(|p| p.path().is_some_and(|path| same(&path, &me))) {
                // SAFETY: a message without pointers.
                unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
                closing.push(process);
            }
        }
        for process in closing {
            // SAFETY: the handle is open until `process` is dropped.
            unsafe { WaitForSingleObject(process.0, 3000) };
        }
    }

    /// The installer renames a program that runs: "brainlink-app.exe.2027….old".
    pub(super) fn same(other: &Path, me: &Path) -> bool {
        let lower = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().to_lowercase();
        lower(other.parent().map(Path::as_os_str)) == lower(me.parent().map(Path::as_os_str))
            && lower(other.file_name()).starts_with(&lower(me.file_name()))
    }

    struct Process(HANDLE);

    impl Process {
        fn of(window: HWND) -> Option<Process> {
            let mut id = 0;
            // SAFETY: `id` outlives the call.
            unsafe { GetWindowThreadProcessId(window, &mut id) };
            if id == 0 || id == std::process::id() {
                return None;
            }
            // SAFETY: no pointers. The result is checked.
            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, id) };
            (!handle.is_null()).then_some(Process(handle))
        }

        fn path(&self) -> Option<PathBuf> {
            let mut name = vec![0u16; 1024];
            let mut len = name.len() as u32;
            // SAFETY: `len` is the size of the buffer, and becomes the length of the name.
            let ok = unsafe { QueryFullProcessImageNameW(self.0, 0, name.as_mut_ptr(), &mut len) };
            (ok != 0).then(|| String::from_utf16_lossy(&name[..len as usize]).into())
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: opened by `of`, and closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn only_x11_with_nvidia_needs_the_other_way() {
        let check = |nvidia, set: &[(&str, &str)]| {
            super::empty_on_x11(nvidia, |name| set.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()))
        };
        let (x11, wayland) = (("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-0"));
        assert!(check(true, &[x11]));
        assert!(check(true, &[x11, wayland, ("GDK_BACKEND", "x11")]));
        assert!(!check(true, &[x11, wayland]));
        assert!(!check(true, &[x11, wayland, ("GDK_BACKEND", "wayland,x11")]));
        assert!(check(true, &[x11, ("GDK_BACKEND", "wayland,x11")]));
        assert!(!check(false, &[x11]));
        assert!(!check(true, &[x11, (super::SHARE_MEMORY, "0")]));
    }

    #[cfg(windows)]
    #[test]
    fn finds_older_windows_of_the_same_installation() {
        let same = |a: &str, b: &str| super::older::same(a.as_ref(), b.as_ref());
        let me = r"C:\Users\me\.brainlink\bin\brainlink-app.exe";
        assert!(same(r"c:\users\me\.brainlink\bin\BrainLink-app.exe", me));
        assert!(same(r"C:\Users\me\.brainlink\bin\brainlink-app.exe.20270101194512.old", me));
        assert!(!same(r"C:\Users\me\.brainlink\bin\brainlink.exe", me));
        assert!(!same(r"C:\code\target\debug\brainlink-app.exe", me));
        assert!(!same(r"C:\Windows\explorer.exe", me));
    }
}
