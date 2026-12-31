//! Main-thread Quick Look view ownership.
//!
//! This module is the only place that retains `QLPreviewView` values. The
//! coordination layer stores only opaque view IDs and dispatchers; AppKit
//! objects stay on the thread that created them.

use objc2::{
    extern_class, rc::Retained, runtime::AnyClass, ClassType, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSURL};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::Path,
    sync::{mpsc, Arc},
};
use tauri::{Runtime, WebviewWindow};

#[link(name = "QuickLookUI", kind = "framework")]
unsafe extern "C" {}

extern_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QLPreviewView"]
    struct QLPreviewView;
);

pub(super) type NativeViewId = u64;
pub(super) type MainThreadTask = Box<dyn FnOnce() + Send + 'static>;
pub(super) type MainThreadDispatcher =
    Arc<dyn Fn(MainThreadTask) -> Result<(), String> + Send + Sync>;
pub(super) type ParentResolver =
    dyn Fn(MainThreadMarker) -> Result<Retained<NSView>, String> + Send + Sync;

#[cfg(feature = "native-qa")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NativeViewMetrics {
    pub(super) creations: usize,
    pub(super) binds: usize,
    pub(super) refreshes: usize,
    pub(super) frame_updates: usize,
    pub(super) detachments: usize,
    pub(super) closes: usize,
}

#[derive(Default)]
struct NativeViewStore {
    next_id: NativeViewId,
    views: HashMap<NativeViewId, Retained<QLPreviewView>>,
    #[cfg(feature = "native-qa")]
    metrics: NativeViewMetrics,
}

thread_local! {
    static NATIVE_VIEW_STORE: RefCell<NativeViewStore> = RefCell::new(NativeViewStore {
        next_id: 1,
        views: HashMap::new(),
        #[cfg(feature = "native-qa")]
        metrics: NativeViewMetrics::default(),
    });
}

pub(super) fn available() -> bool {
    AnyClass::get(c"QLPreviewView").is_some()
}

fn main_thread() -> Result<MainThreadMarker, String> {
    MainThreadMarker::new().ok_or_else(|| "macos_quick_look_main_thread_unavailable".to_string())
}

pub(super) fn parent_for_window<R: Runtime + 'static>(
    window: &WebviewWindow<R>,
) -> Box<ParentResolver> {
    let window = window.clone();
    Box::new(move |_marker| {
        let ptr = window
            .ns_view()
            .map_err(|error| format!("macos_quick_look_parent_unavailable:{error}"))?;
        // SAFETY: Tauri supplies a borrowed NSView for this live window. Resolve
        // and retain it in one main-thread turn, before any further AppKit calls.
        unsafe { Retained::retain(ptr.cast::<NSView>()) }
            .filter(|parent| parent.window().is_some())
            .ok_or_else(|| "macos_quick_look_parent_unavailable".to_string())
    })
}

pub(super) fn dispatcher_for_window<R: Runtime + 'static>(
    window: &WebviewWindow<R>,
) -> MainThreadDispatcher {
    let window = window.clone();
    Arc::new(move |task| {
        window
            .run_on_main_thread(task)
            .map_err(|error| format!("macos_quick_look_main_thread_unavailable:{error}"))
    })
}

pub(super) fn dispatch_sync<T, E, F>(dispatcher: MainThreadDispatcher, task: F) -> Result<T, E>
where
    T: Send + 'static,
    E: From<String> + Send + 'static,
    F: FnOnce() -> Result<T, E> + Send + 'static,
{
    let (sender, receiver) = mpsc::sync_channel(1);
    dispatcher(Box::new(move || {
        let _ = sender.send(task());
    }))
    .map_err(E::from)?;
    receiver
        .recv()
        .map_err(|_| E::from("macos_quick_look_main_thread_unavailable".to_string()))?
}

pub(super) fn create_native_view(
    resolve_parent: &ParentResolver,
    staged_path: &Path,
    bounds: crate::file_workspace::integration::types::PreviewNativeBounds,
) -> Result<NativeViewId, String> {
    let marker = main_thread()?;
    let parent = resolve_parent(marker)?;
    let staged_name = staged_path
        .to_str()
        .ok_or_else(|| "macos_quick_look_staged_name_invalid".to_string())?;
    let frame = frame_for_parent(parent.bounds().size.height, bounds);
    let initial_frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
    let view: Option<Retained<QLPreviewView>> = unsafe {
        objc2::msg_send![QLPreviewView::alloc(marker), initWithFrame: initial_frame, style: 0isize]
    };
    let view = view.ok_or_else(|| "macos_quick_look_view_unavailable".to_string())?;
    let path = NSString::from_str(staged_name);
    let url = NSURL::fileURLWithPath(&path);
    unsafe {
        // A preview can be replaced many times while its window remains open.
        // Make removal the sole owner of close, including during window teardown.
        let _: () = objc2::msg_send![&*view, setShouldCloseWithWindow: false];
        let _: () = objc2::msg_send![&*view, setPreviewItem: &*url];
        let _: () = objc2::msg_send![&*view, refreshPreviewItem];
    }
    #[cfg(feature = "native-qa")]
    NATIVE_VIEW_STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.metrics.binds += 1;
        store.metrics.refreshes += 1;
    });
    view.as_super().setFrame(frame);
    parent.addSubview(view.as_super());
    NATIVE_VIEW_STORE.with(|store| {
        let mut store = store.borrow_mut();
        let view_id = store.next_id;
        store.next_id = store.next_id.wrapping_add(1).max(1);
        store.views.insert(view_id, view);
        #[cfg(feature = "native-qa")]
        {
            store.metrics.creations += 1;
        }
        Ok(view_id)
    })
}

pub(super) fn update_native_view(
    resolve_parent: &ParentResolver,
    view_id: NativeViewId,
    bounds: crate::file_workspace::integration::types::PreviewNativeBounds,
) -> Result<(), String> {
    let marker = main_thread()?;
    // A queued resize may run after disposal. Look up the retained child
    // before touching the window, and never borrow the store across AppKit.
    let view = NATIVE_VIEW_STORE
        .with(|store| store.borrow().views.get(&view_id).cloned())
        .ok_or_else(|| "macos_quick_look_native_view_missing".to_string())?;
    let parent = resolve_parent(marker)?;
    if !view.as_super().isDescendantOf(&parent) {
        return Err("macos_quick_look_parent_unavailable".to_string());
    }
    let frame = frame_for_parent(parent.bounds().size.height, bounds);
    view.as_super().setFrame(frame);
    #[cfg(feature = "native-qa")]
    NATIVE_VIEW_STORE.with(|store| store.borrow_mut().metrics.frame_updates += 1);
    Ok(())
}

pub(super) fn frame_for_parent(
    parent_height: f64,
    bounds: crate::file_workspace::integration::types::PreviewNativeBounds,
) -> NSRect {
    NSRect::new(
        NSPoint::new(
            bounds.x as f64,
            parent_height - bounds.y as f64 - bounds.height as f64,
        ),
        NSSize::new(bounds.width as f64, bounds.height as f64),
    )
}

pub(super) fn remove_native_view(view_id: NativeViewId) -> Result<(), String> {
    main_thread()?;
    // Retire the ID before calling out to Quick Look. Reentrant or repeated
    // cleanup must not close the same instance twice.
    let Some(view) = NATIVE_VIEW_STORE.with(|store| store.borrow_mut().views.remove(&view_id))
    else {
        return Ok(());
    };
    unsafe {
        let _: () = objc2::msg_send![&*view, close];
    }
    view.as_super().removeFromSuperview();
    #[cfg(feature = "native-qa")]
    NATIVE_VIEW_STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.metrics.closes += 1;
        store.metrics.detachments += 1;
    });
    Ok(())
}

#[cfg(feature = "native-qa")]
pub(super) fn native_view_is_attached(view_id: NativeViewId, parent: &NSView) -> bool {
    NATIVE_VIEW_STORE
        .with(|store| store.borrow().views.get(&view_id).cloned())
        .is_some_and(|view| view.as_super().isDescendantOf(parent))
}

#[cfg(feature = "native-qa")]
pub(super) fn reset_native_view_metrics() {
    NATIVE_VIEW_STORE.with(|store| {
        store.borrow_mut().metrics = NativeViewMetrics::default();
    });
}

#[cfg(feature = "native-qa")]
pub(super) fn native_view_metrics() -> NativeViewMetrics {
    NATIVE_VIEW_STORE.with(|store| store.borrow().metrics)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_thread_rejects_create_update_and_cleanup_before_accessing_appkit() {
        std::thread::spawn(|| {
            let bounds = crate::file_workspace::integration::types::PreviewNativeBounds {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            };
            let resolve_parent = |_| panic!("worker tried to resolve the parent");
            let expected = "macos_quick_look_main_thread_unavailable";
            assert_eq!(
                create_native_view(&resolve_parent, Path::new("fixture.pdf"), bounds).unwrap_err(),
                expected
            );
            assert_eq!(
                update_native_view(&resolve_parent, 1, bounds).unwrap_err(),
                expected
            );
            assert_eq!(remove_native_view(1).unwrap_err(), expected);
        })
        .join()
        .expect("worker finished");
    }

    #[test]
    fn frame_updates_change_geometry_without_changing_owner_identity() {
        let first = frame_for_parent(
            900.0,
            crate::file_workspace::integration::types::PreviewNativeBounds {
                x: 10,
                y: 20,
                width: 400,
                height: 300,
            },
        );
        let second = frame_for_parent(
            900.0,
            crate::file_workspace::integration::types::PreviewNativeBounds {
                x: 30,
                y: 40,
                width: 500,
                height: 350,
            },
        );
        assert_ne!(first, second);
    }
}
