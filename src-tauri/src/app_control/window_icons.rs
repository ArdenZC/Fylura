//! Tauri decodes only the first ICO entry (16px). Load both Windows icon
//! slots from the complete multi-resolution resource embedded by tauri-winres.
use std::sync::atomic::{AtomicIsize, Ordering};
use tauri::{Runtime, WebviewWindow, WindowEvent};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            WindowsAndMessaging::{
                DestroyIcon, LoadImageW, SendMessageW, HICON, ICON_BIG, ICON_SMALL, IMAGE_ICON,
                LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON, WM_SETICON,
            },
        },
    },
};

// tauri-winres::WindowsResource::set_icon uses group ID 32512 in the EXE.
const APP_ICON: PCWSTR = PCWSTR(32512usize as _);

#[derive(Default)]
struct WindowIcons {
    small: AtomicIsize,
    large: AtomicIsize,
}

impl WindowIcons {
    fn update(&self, hwnd: HWND, dpi: u32) {
        // SAFETY: use only the running executable's module and the HWND supplied
        // by Tauri. LoadImageW without LR_SHARED gives us owned icon handles.
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            for (kind, metric, slot) in [
                (ICON_SMALL, SM_CXSMICON, &self.small),
                (ICON_BIG, SM_CXICON, &self.large),
            ] {
                let size = GetSystemMetricsForDpi(metric, dpi);
                if size <= 0 {
                    continue;
                }
                let Ok(icon) = LoadImageW(
                    Some(HINSTANCE(module.0)),
                    APP_ICON,
                    IMAGE_ICON,
                    size,
                    size,
                    LR_DEFAULTCOLOR,
                ) else {
                    // Preserve the current icon if the resource is unavailable.
                    continue;
                };
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(kind as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
                // Never destroy the original icon owned by Tauri.
                release(slot.swap(icon.0 as isize, Ordering::Relaxed));
            }
        }
    }
}

fn release(handle: isize) {
    if handle != 0 {
        // SAFETY: only our own detached, non-shared handles reach this point.
        unsafe {
            let _ = DestroyIcon(HICON(handle as _));
        }
    }
}

pub(super) fn install<R: Runtime>(window: &WebviewWindow<R>) {
    let Ok(handle) = window.hwnd() else { return };
    // Tauri and the native UI helpers can use different windows-rs versions.
    let handle = HWND(handle.0);
    let raw = handle.0 as isize;
    let icons = WindowIcons::default();
    // SAFETY: this is the newly built main window, before its first show.
    icons.update(handle, unsafe { GetDpiForWindow(handle) });
    window.on_window_event(move |event| match event {
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
            icons.update(HWND(raw as _), (scale_factor * 96.0).round() as u32);
        }
        WindowEvent::Destroyed => {
            release(icons.small.swap(0, Ordering::Relaxed));
            release(icons.large.swap(0, Ordering::Relaxed));
        }
        _ => {}
    });
}
