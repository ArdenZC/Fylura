//! Best-effort thread-local Windows EcoQoS hint for dedicated background work.

use std::mem::size_of;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadInformation, ThreadPowerThrottling,
    THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
    THREAD_POWER_THROTTLING_STATE,
};

pub fn set_current_thread_background_qos() -> bool {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
    };
    unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            &state as *const THREAD_POWER_THROTTLING_STATE as *const std::ffi::c_void,
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        ) != 0
    }
}

pub fn reset_current_thread_power_throttling() {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    let _ = unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            &state as *const THREAD_POWER_THROTTLING_STATE as *const std::ffi::c_void,
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        )
    };
}

/// EcoQoS requests efficient execution but does not lower disk I/O priority.
/// Background mode also lowers resource priorities for the calling thread.
/// Only restore modes we successfully entered, on that same thread.
pub(crate) struct BackgroundIo(std::marker::PhantomData<std::rc::Rc<()>>);

impl BackgroundIo {
    pub(crate) fn enter() -> Option<Self> {
        use windows_sys::Win32::System::Threading::{
            SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
        };
        let entered =
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        if entered != 0 {
            Some(Self(std::marker::PhantomData))
        } else {
            None
        }
    }
}

impl Drop for BackgroundIo {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::{
            SetThreadPriority, THREAD_MODE_BACKGROUND_END,
        };
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
    }
}

#[cfg(test)]
#[test]
fn background_io_only_restores_its_own_thread_scope() {
    std::thread::spawn(|| {
        let outer = BackgroundIo::enter().expect("enter Windows background mode");
        assert!(BackgroundIo::enter().is_none());
        assert!(
            BackgroundIo::enter().is_none(),
            "nested attempt must leave outer mode intact"
        );
        drop(outer);
        assert!(BackgroundIo::enter().is_some(), "worker can be reused");
    })
    .join()
    .unwrap();
}
