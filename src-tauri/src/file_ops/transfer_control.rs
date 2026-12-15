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
    limit_mib: Option<u32>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    waiting: bool,
    pause_requested: bool,
    paused: bool,
    limit_mib: u32,
}

struct Active {
    preview_id: String,
    cancel: Arc<AtomicBool>,
    status: Status,
}

// Exclusive OperationCancellationToken owns this transient control slot. It
// holds neither operations nor tickets and cannot create a new execution.
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
pub(crate) struct Admission;

impl Drop for Admission {
    fn drop(&mut self) {
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Admission {
    pub(crate) fn register(preview_id: &str, cancel: Arc<AtomicBool>) -> Result<Self, String> {
        let mut active = ACTIVE.lock().map_err(|_| "transfer_control_unavailable")?;
        if active.is_some() || preview_id.is_empty() || preview_id.len() > 256 {
            return Err("transfer_invalid_admission".into());
        }
        *active = Some(Active {
            preview_id: preview_id.to_owned(),
            cancel,
            status: Status {
                waiting: true,
                pause_requested: false,
                paused: false,
                limit_mib: 0,
            },
        });
        Ok(Self)
    }

    pub(crate) fn acquire(
        &self,
        preview_id: &str,
        cancel: Arc<AtomicBool>,
        priority: bool,
    ) -> Result<ResourceLease, String> {
        let class = if priority {
            WorkClass::Foreground
        } else {
            WorkClass::Interactive
        };
        let request = WorkRequest::new(
            format!("transfer:{preview_id}"),
            class,
            ResourceHints::cpu_io(0, 1),
        )
        .with_cancellation(CancellationToken::from_flag(cancel.clone()));
        let lease = WorkScheduler::global().acquire(request).map_err(|error| {
            if cancel.load(Ordering::Acquire) {
                "transfer_cancelled".to_string()
            } else {
                error.to_string()
            }
        })?;
        if cancel.load(Ordering::Acquire) {
            return Err("transfer_cancelled".into());
        }
        if let Some(active) = ACTIVE
            .lock()
            .map_err(|_| "transfer_control_unavailable")?
            .as_mut()
        {
            active.status.waiting = false;
        }
        Ok(lease)
    }
}

pub(crate) fn control(request: ControlRequest) -> Result<Status, String> {
    let mut active = ACTIVE.lock().map_err(|_| "transfer_control_unavailable")?;
    let task = active
        .as_mut()
        .filter(|t| t.preview_id == request.preview_id)
        .ok_or("transfer_not_active")?;
    let status = &mut task.status;
    if let Some(limit) = request.limit_mib {
        if limit > 1024 {
            return Err("transfer_invalid_limit".into());
        }
        status.limit_mib = limit;
    }
    if let Some(pause) = request.pause {
        status.pause_requested = pause;
    }
    Ok(Status {
        waiting: status.waiting,
        paused: status.paused,
        pause_requested: status.pause_requested,
        limit_mib: status.limit_mib,
    })
}

// Never park in a claim, commit or rollback. Cancellation and application
// shutdown use the same flag as the journaled operation.
pub(super) fn boundary(cancel: &Arc<AtomicBool>) {
    loop {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(task) = active
            .as_mut()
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
        let limit = ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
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
        let cancel = Arc::new(AtomicBool::new(false));
        let _admission = Admission::register("one", cancel.clone()).unwrap();
        let command = |id: &str, pause| {
            control(ControlRequest {
                preview_id: id.to_owned(),
                pause,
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
    }
}
