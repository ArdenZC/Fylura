use crate::file_workspace::WorkClass;
use crate::scheduler::{
    CancellationToken, ResourceHints, ResourceLease, WorkRequest, WorkScheduler,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlRequest {
    pub(super) preview_id: String,
    pub(super) priority: Option<bool>,
    pub(super) pause: Option<bool>,
    pub(super) cancel: Option<bool>,
    pub(super) limit_mib: Option<u32>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    waiting: bool,
    pause_requested: bool,
    paused: bool,
    limit_mib: u32,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    preview_id: String,
    source: String,
    destination: String,
    completed: usize,
    total: usize,
    priority: bool,
    #[serde(flatten)]
    status: Status,
}
struct Active {
    task: Task,
    reserved: bool,
    cancel: Arc<AtomicBool>,
    token: Option<super::OperationCancellationToken>,
    resources: Option<(ResourceLease, super::OperationRunGuard)>,
}

// Queue metadata never grants execution authority. The Transfer runtime still
// consumes the exact preview once and revalidates it after scheduling.
static QUEUE: Mutex<Vec<Active>> = Mutex::new(Vec::new());
pub(crate) struct Admission {
    id: String,
    pub(super) cancel: Arc<AtomicBool>,
}

pub(super) fn admitted(id: &str) -> bool {
    QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|t| t.task.preview_id == id)
}

pub(crate) fn list() -> Vec<Task> {
    QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|t| t.task.clone())
        .collect()
}

pub(super) fn cancel_waiting() {
    for task in QUEUE.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        task.cancel.store(true, Ordering::Release);
    }
}
pub(super) fn cancel_current(token: &super::OperationCancellationToken) {
    let queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(active) = queue.iter().find(|t| {
        t.resources.is_some()
            && t.token
                .as_ref()
                .is_some_and(|v| Arc::ptr_eq(&v.running, &token.running))
    }) {
        active.cancel.store(true, Ordering::Release);
    } else {
        token.cancel.store(true, Ordering::Release);
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        QUEUE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|t| t.task.preview_id != self.id);
    }
}
fn sort(queue: &mut [Active]) {
    queue.sort_by_key(|t| (!t.reserved, t.task.status.pause_requested, !t.task.priority));
}
impl Admission {
    pub(crate) fn register(
        id: &str,
        priority: bool,
        source: String,
        destination: String,
        total: usize,
    ) -> Result<Self, String> {
        let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
        if queue.len() >= 4 {
            return Err("transfer_queue_full".into());
        }
        if id.is_empty() || id.len() > 256 || queue.iter().any(|t| t.task.preview_id == id) {
            return Err("transfer_invalid_admission".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        queue.push(Active {
            reserved: false,
            cancel: cancel.clone(),
            token: None,
            resources: None,
            task: Task {
                preview_id: id.to_owned(),
                priority,
                source,
                destination,
                completed: 0,
                total,
                status: Status {
                    waiting: true,
                    pause_requested: false,
                    paused: false,
                    limit_mib: 0,
                },
            },
        });
        sort(&mut queue);
        Ok(Self {
            id: id.to_owned(),
            cancel,
        })
    }
    pub(crate) fn acquire(&self, token: &super::OperationCancellationToken) -> Result<(), String> {
        acquire(&self.cancel, token)
    }
}
fn acquire(
    cancel: &Arc<AtomicBool>,
    token: &super::OperationCancellationToken,
) -> Result<(), String> {
    // Queue wait has no expiry. An invalidated preview is rejected when
    // take_transfer_with_sources rechecks its tickets and filesystem identity.
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("transfer_cancelled".into());
        }
        let turn = {
            let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
            let index = queue
                .iter()
                .position(|t| Arc::ptr_eq(&t.cancel, cancel))
                .ok_or("transfer_not_active")?;
            let task = &mut queue[index];
            task.task.status.paused = task.task.status.pause_requested;
            if index == 0 && !task.task.status.paused {
                task.reserved = true;
                Some((task.task.preview_id.clone(), task.task.priority))
            } else {
                None
            }
        };
        let Some((id, high)) = turn else {
            std::thread::sleep(Duration::from_millis(40));
            continue;
        };
        let class = if high {
            WorkClass::Foreground
        } else {
            WorkClass::Interactive
        };
        let request =
            WorkRequest::new(format!("transfer:{id}"), class, ResourceHints::cpu_io(0, 1))
                .with_cancellation(CancellationToken::from_flag(cancel.clone()));
        let lease = WorkScheduler::global().acquire(request).map_err(|e| {
            if cancel.load(Ordering::Acquire) {
                "transfer_cancelled".to_string()
            } else {
                e.to_string()
            }
        })?;
        let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
        if cancel.load(Ordering::Acquire) {
            return Err("transfer_cancelled".into());
        }
        let task = queue
            .first_mut()
            .filter(|t| Arc::ptr_eq(&t.cancel, cancel))
            .ok_or("transfer_not_active")?;
        if !task.task.status.pause_requested {
            if let Ok(guard) = token.begin() {
                task.resources = Some((lease, guard));
                task.token = Some(token.clone());
                task.task.status.waiting = false;
                return Ok(());
            }
        }
        task.reserved = false;
        sort(&mut queue);
        drop(queue);
        drop(lease);
        std::thread::sleep(Duration::from_millis(40));
    }
}

pub(crate) fn control(request: ControlRequest) -> Result<Status, String> {
    let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
    let task = queue
        .iter_mut()
        .find(|t| t.task.preview_id == request.preview_id)
        .ok_or("transfer_not_active")?;
    if request.limit_mib.is_some_and(|v| v > 1024) {
        return Err("transfer_invalid_limit".into());
    }
    if let Some(high) = request.priority {
        if task.reserved {
            return Err("transfer_already_running".into());
        }
        task.task.priority = high;
    }
    if request.cancel == Some(true) {
        task.cancel.store(true, Ordering::Release);
    }
    if let Some(limit) = request.limit_mib {
        task.task.status.limit_mib = limit;
    }
    if let Some(pause) = request.pause {
        task.task.status.pause_requested = pause;
    }
    let status = task.task.status.clone();
    sort(&mut queue);
    Ok(status)
}

// Release only between journaled items, after all claims from the previous
// mutation are settled. Every resumed item must pass Transfer validation.
pub(super) fn boundary(cancel: &Arc<AtomicBool>, completed: usize) -> bool {
    let token = {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = queue.iter_mut().find(|t| Arc::ptr_eq(cancel, &t.cancel)) else {
            return false;
        };
        active.task.completed = completed;
        if !active.task.status.pause_requested || cancel.load(Ordering::Acquire) {
            return false;
        }
        active.task.status.paused = true;
        active.task.status.waiting = true;
        active.reserved = false;
        drop(active.resources.take());
        let owner = active.token.clone();
        sort(&mut queue);
        owner
    };
    if let Some(token) = token {
        if acquire(cancel, &token).is_err() {
            cancel.store(true, Ordering::Release);
        }
    }
    true
}

#[cfg(target_os = "macos")]
pub(crate) fn streaming_required(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| {
        QUEUE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|task| std::ptr::eq(flag, task.cancel.as_ref()) && task.task.status.limit_mib > 0)
    })
}

// Average pacing on the existing progress stream. OS fast copies with no
// incremental progress cannot provide a sub-file throughput guarantee.
pub(super) fn pace(cancel: &Arc<AtomicBool>, bytes: u64) {
    let mut remaining = bytes as f64;
    while remaining > 0.0 && !cancel.load(Ordering::Acquire) {
        let limit = QUEUE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|t| Arc::ptr_eq(cancel, &t.cancel))
            .map_or(0, |task| task.task.status.limit_mib);
        if limit == 0 {
            return;
        }
        // Apply rate changes prospectively. Repricing earlier sleeps at
        // the latest limit would erase debt on a speed-up or double-charge
        // already paced bytes on a slow-down.
        let rate = limit as f64 * 1048576.;
        let interval = Duration::from_secs_f64(remaining / rate);
        if interval.is_zero() {
            return;
        }
        let started = Instant::now();
        std::thread::sleep(interval.min(Duration::from_millis(40)));
        remaining -= started.elapsed().as_secs_f64() * rate;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_controls_and_paused_tasks_yield_execution() {
        let token = super::super::OperationCancellationToken::default();
        let add = |id| Admission::register(id, false, "source".into(), "target".into(), 3);
        let a = add("a").unwrap();
        a.acquire(&token).unwrap();
        let b = add("b").unwrap();
        let c = add("c").unwrap();
        let d = add("d").unwrap();
        assert!(add("e").is_err());
        let cmd = |id: &str, pause, priority, cancel| {
            control(ControlRequest {
                preview_id: id.into(),
                priority,
                pause,
                cancel,
                limit_mib: None,
            })
        };
        cmd("c", None, Some(true), None).unwrap();
        assert_eq!(list()[1].preview_id, "c");
        cmd("b", None, None, Some(true)).unwrap();
        assert!(b.acquire(&token).is_err());
        drop(b);
        cmd("a", Some(true), None, None).unwrap();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| boundary(&a.cancel, 1));
            let start = Instant::now();
            while !list().iter().any(|t| t.status.paused)
                && start.elapsed() < Duration::from_secs(2)
            {
                std::thread::yield_now();
            }
            if !list().iter().any(|t| t.status.paused) {
                a.cancel.store(true, Ordering::Release);
                panic!("not paused");
            }
            c.acquire(&token).unwrap();
            cmd("a", Some(false), None, None).unwrap();
            cmd("d", None, None, Some(true)).unwrap();
            drop(d);
            assert!(!c.cancel.load(Ordering::Acquire));
            drop(c);
            assert!(worker.join().unwrap());
        });
        assert_eq!(list()[0].completed, 1);
        assert!(token.begin().is_err());
        drop(a);
        let _next = token.begin().unwrap();
        assert!(cmd("a", None, None, Some(true)).is_err());
        assert!(!token.cancel.load(Ordering::Acquire));
    }
}
