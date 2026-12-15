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
    preview_id: String,
    pause: Option<bool>,
    cancel: Option<bool>,
    limit_mib: Option<u32>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    waiting: bool,
    pause_requested: bool,
    paused: bool,
    limit_mib: u32,
}

struct Active {
    priority: bool,
    reserved: bool,
    preview_id: String,
    cancel: Arc<AtomicBool>,
    status: Status,
}

// Only transient scheduling metadata. Preview, ticket and journal ownership
// remain in the existing Transfer runtime. No recovery by replaying IDs.
static QUEUE: Mutex<Vec<Active>> = Mutex::new(Vec::new());
pub(crate) struct Admission {
    id: String,
    queued_cancel: Arc<AtomicBool>,
    priority: bool,
    deadline: Instant,
    guard: Option<super::OperationRunGuard>,
}

impl Drop for Admission {
    fn drop(&mut self) {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        queue.retain(|task| task.preview_id != self.id);
        // Remove the ID before releasing the shared cancellation token, so
        // a late cancel cannot affect a different operation.
        drop(self.guard.take());
    }
}

pub(super) fn admitted(id: &str) -> bool {
    QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|task| task.preview_id == id)
}

pub(super) fn cancel_waiting() {
    for task in QUEUE.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        task.cancel.store(true, Ordering::Release);
    }
}

impl Admission {
    pub(crate) fn register(preview_id: &str, priority: bool) -> Result<Self, String> {
        let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
        if queue.len() >= 4
            || preview_id.is_empty()
            || preview_id.len() > 256
            || queue.iter().any(|task| task.preview_id == preview_id)
        {
            return Err("transfer_invalid_admission".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let at = if priority {
            queue
                .iter()
                .position(|task| !task.reserved && !task.priority)
                .unwrap_or(queue.len())
        } else {
            queue.len()
        };
        queue.insert(
            at,
            Active {
                preview_id: preview_id.to_owned(),
                cancel: cancel.clone(),
                priority,
                reserved: false,
                status: Status {
                    waiting: true,
                    pause_requested: false,
                    paused: false,
                    limit_mib: 0,
                },
            },
        );
        Ok(Self {
            id: preview_id.to_owned(),
            queued_cancel: cancel,
            priority,
            guard: None,
            deadline: Instant::now() + Duration::from_secs(120),
        })
    }

    fn reserve(&self) -> Result<bool, String> {
        let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
        if self.queued_cancel.load(Ordering::Acquire) {
            return Err("transfer_cancelled".into());
        }
        if Instant::now() >= self.deadline {
            return Err("operation_preview_stale".into());
        }
        if let Some(first) = queue.first_mut().filter(|task| task.preview_id == self.id) {
            first.reserved = true;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn acquire(
        &mut self,
        token: &super::OperationCancellationToken,
    ) -> Result<ResourceLease, String> {
        while !self.reserve()? {
            std::thread::sleep(Duration::from_millis(40));
        }
        let class = if self.priority {
            WorkClass::Foreground
        } else {
            WorkClass::Interactive
        };
        let request = WorkRequest::new(
            format!("transfer:{}", self.id),
            class,
            ResourceHints::cpu_io(0, 1),
        )
        .with_cancellation(CancellationToken::from_flag(self.queued_cancel.clone()));
        let lease = WorkScheduler::global()
            .acquire_until(request, Some(self.deadline))
            .map_err(|error| {
                if self.queued_cancel.load(Ordering::Acquire) {
                    "transfer_cancelled".to_string()
                } else {
                    error.to_string()
                }
            })?;
        let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
        let front = queue
            .first_mut()
            .filter(|task| task.preview_id == self.id)
            .ok_or("transfer_not_active")?;
        if self.queued_cancel.load(Ordering::Acquire) {
            return Err("transfer_cancelled".into());
        }
        if Instant::now() >= self.deadline {
            return Err("operation_preview_stale".into());
        }
        self.guard = Some(token.begin()?);
        front.cancel = token.cancel.clone();
        front.status.waiting = false;
        Ok(lease)
    }
}

pub(crate) fn control(request: ControlRequest) -> Result<Status, String> {
    let mut queue = QUEUE.lock().map_err(|_| "transfer_control_unavailable")?;
    let task = queue
        .iter_mut()
        .find(|task| task.preview_id == request.preview_id)
        .ok_or("transfer_not_active")?;
    if request.cancel == Some(true) {
        task.cancel.store(true, Ordering::Release);
    }
    if let Some(limit) = request.limit_mib {
        if limit > 1024 {
            return Err("transfer_invalid_limit".into());
        }
        task.status.limit_mib = limit;
    }
    if let Some(pause) = request.pause {
        task.status.pause_requested = pause;
    }
    Ok(task.status.clone())
}

// Never park in a claim, commit or rollback. Cancellation and application
// shutdown use the same flag as the journaled operation.
pub(super) fn boundary(cancel: &Arc<AtomicBool>) {
    loop {
        let mut active = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(task) = active
            .first_mut()
            .filter(|task| Arc::ptr_eq(cancel, &task.cancel))
        else {
            return;
        };
        task.status.paused = task.status.pause_requested && !cancel.load(Ordering::Acquire);
        if !task.status.paused {
            return;
        }
        drop(active);
        std::thread::sleep(Duration::from_millis(40));
    }
}

// Average pacing on the existing progress stream. OS fast copies with no
// incremental progress cannot provide a sub-file throughput guarantee.
pub(super) fn pace(cancel: &Arc<AtomicBool>, bytes: u64) {
    let started = Instant::now();
    while bytes > 0 && !cancel.load(Ordering::Acquire) {
        let limit = QUEUE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .first()
            .filter(|task| Arc::ptr_eq(cancel, &task.cancel))
            .map_or(0, |task| task.status.limit_mib);
        if limit == 0 {
            return;
        }
        let budget = Duration::from_secs_f64(bytes as f64 / (limit as f64 * 1048576.));
        let remaining = budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(40)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_matching_transfer_can_park_and_cancel_unblocks_it() {
        let admission = Admission::register("one", false).unwrap();
        assert!(admission.reserve().unwrap());
        let normal = Admission::register("normal", false).unwrap();
        let urgent = Admission::register("urgent", true).unwrap();
        assert!(!urgent.reserve().unwrap());
        assert!(!normal.reserve().unwrap());
        assert!(Admission::register("urgent", true).is_err());
        let cancel = admission.queued_cancel.clone();
        let command = |id: &str, pause| {
            control(ControlRequest {
                preview_id: id.to_owned(),
                pause,
                cancel: None,
                limit_mib: None,
            })
        };
        assert!(command("old", Some(true)).is_err());
        assert!(!command("one", Some(true)).unwrap().paused);
        boundary(&Arc::new(AtomicBool::new(false)));
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| boundary(&cancel));
            let start = Instant::now();
            while !command("one", None).unwrap().paused && start.elapsed() < Duration::from_secs(2)
            {
                std::thread::yield_now();
            }
            let paused = command("one", None).unwrap().paused;
            cancel.store(true, Ordering::Release);
            worker.join().unwrap();
            assert!(paused);
        });
        assert!(!command("one", None).unwrap().paused);
        drop(admission);
        assert!(urgent.reserve().unwrap());
        control(ControlRequest {
            preview_id: "normal".into(),
            pause: None,
            cancel: Some(true),
            limit_mib: None,
        })
        .unwrap();
        assert!(normal.reserve().is_err());
        assert!(!urgent.queued_cancel.load(Ordering::Acquire));
        assert!(admitted("urgent"));
        drop(urgent);
        assert!(!admitted("urgent"));
        drop(normal);
        let token = super::super::OperationCancellationToken::default();
        let mut owned = Admission::register("task", false).unwrap();
        let lease = owned.acquire(&token).unwrap();
        assert!(token.begin().is_err());
        drop(lease);
        drop(owned);
        let _next = token.begin().unwrap();
        assert!(command("task", Some(true)).is_err());
        assert!(!token.cancel.load(Ordering::Acquire));
    }
}
