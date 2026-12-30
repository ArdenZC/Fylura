//! STA lifetime for the single invocation in the isolated menu executable.

use std::{
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};
use windows::{
    core::IUnknown,
    Win32::{
        System::Ole::{OleFlushClipboard, OleInitialize, OleUninitialize},
        UI::Shell::{SHCreateThreadRef, SHSetInstanceExplorer, SHSetThreadRef},
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, WAIT_FAILED},
    System::{DataExchange::GetClipboardOwner, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::{
        DispatchMessageW, EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
        MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG, MWMO_INPUTAVAILABLE,
        PM_REMOVE, QS_ALLINPUT, WM_QUIT,
    },
};

// SHCreateThreadRef updates this LONG with interlocked operations. Its address
// must stay valid even for a broken extension holding a reference at shutdown.
static SHELL_REFS: AtomicI32 = AtomicI32::new(0);
const STARTUP_GRACE: Duration = Duration::from_millis(400);
const BACKGROUND_LIMIT: Duration = Duration::from_secs(30 * 60);

struct Ole;
impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() }
    }
}

pub(super) struct ShellHost {
    baseline: i32,
    _reference: IUnknown,
    _ole: Ole,
}

impl ShellHost {
    pub(super) fn start() -> windows::core::Result<Self> {
        unsafe { OleInitialize(None)? };
        let ole = Ole;
        let mut reference = None;
        unsafe { SHCreateThreadRef(SHELL_REFS.as_ptr(), &mut reference)? };
        let reference = reference.ok_or_else(windows::core::Error::empty)?;
        unsafe {
            SHSetThreadRef(&reference)?;
            SHSetInstanceExplorer(&reference);
        }
        Ok(Self {
            baseline: SHELL_REFS.load(Ordering::Acquire),
            _reference: reference,
            _ole: ole,
        })
    }

    pub(super) fn pump_until_idle(&self) {
        let start = Instant::now();
        // Some extensions create their first window on a worker without
        // taking a process reference. Also keep such dialogs responsive.
        while keep_alive(
            start.elapsed(),
            SHELL_REFS.load(Ordering::Acquire) > self.baseline,
            has_visible_window,
        ) {
            let wait = unsafe {
                MsgWaitForMultipleObjectsEx(
                    0,
                    std::ptr::null(),
                    100,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if wait == WAIT_FAILED {
                break;
            }
            let mut msg = MSG::default();
            // Bound each batch so continuous posted messages cannot hide
            // expiry of the isolated host.
            for _ in 0..64 {
                if unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } == 0 {
                    break;
                }
                if msg.message != WM_QUIT {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
        // An asynchronous verb may publish its data after InvokeCommand.
        let _ = flush_owned_clipboard();
    }
}

impl Drop for ShellHost {
    fn drop(&mut self) {
        unsafe {
            SHSetInstanceExplorer(None);
            let _ = SHSetThreadRef(None);
        }
        // Fields drop in order: release the host reference before leaving OLE.
    }
}

fn keep_alive(elapsed: Duration, referenced: bool, visible: impl FnOnce() -> bool) -> bool {
    elapsed < STARTUP_GRACE || (referenced && elapsed < BACKGROUND_LIMIT) || visible()
}

fn has_visible_window() -> bool {
    unsafe extern "system" fn visit(hwnd: HWND, found: LPARAM) -> i32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == std::process::id() && unsafe { IsWindowVisible(hwnd) } != 0 {
            // EnumWindows is synchronous and found points into its caller.
            unsafe { *(found as *mut bool) = true };
            return 0;
        }
        1
    }
    let mut found = false;
    unsafe { EnumWindows(Some(visit), &mut found as *mut bool as LPARAM) };
    found
}

pub(super) fn flush_owned_clipboard() -> windows::core::Result<()> {
    // Never flush another application's clipboard, or another apartment's
    // data. Recheck ownership on each retry if a clipboard viewer has it open.
    for attempt in 0..5 {
        let owner = unsafe { GetClipboardOwner() };
        if owner.is_null()
            || unsafe {
                GetWindowThreadProcessId(owner, std::ptr::null_mut()) != GetCurrentThreadId()
            }
        {
            return Ok(());
        }
        let result = unsafe { OleFlushClipboard() };
        if result.is_ok() || attempt == 4 {
            return result;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_pumps_for_startup_references_or_visible_dialogs_then_retires() {
        assert!(keep_alive(Duration::ZERO, false, || false));
        assert!(keep_alive(STARTUP_GRACE, true, || false));
        assert!(keep_alive(STARTUP_GRACE, false, || true));
        assert!(!keep_alive(STARTUP_GRACE, false, || false));
        assert!(keep_alive(BACKGROUND_LIMIT, true, || true));
        assert!(!keep_alive(BACKGROUND_LIMIT, true, || false));
    }
}
