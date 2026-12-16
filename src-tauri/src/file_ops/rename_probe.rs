//! Thread-local probes only for opt-in real rename qualification. The synchronous
//! harness never enters WorkScheduler. Pool wait is a subset of journal time
//! when nested. Filesystem phase includes identity validation and excludes
//! nested journal calls. CPU is GetThreadTimes, not process or idle time.
use std::cell::Cell;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Default)]
struct State {
    phase: &'static str,
    batch: usize,
    journal: u128,
    database: u128,
    filesystem: u128,
    preview: u128,
}
thread_local! {
    static STATE: Cell<Option<State>> = const { Cell::new(None) };
}
#[cfg(windows)]
fn cpu() -> u64 {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentThread, GetThreadTimes},
    };
    let mut c = FILETIME::default();
    let mut e = FILETIME::default();
    let mut k = FILETIME::default();
    let mut u = FILETIME::default();
    // SAFETY: current thread pseudo-handle, four distinct writable local outputs.
    assert_ne!(
        unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) },
        0
    );
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    (ticks(k) + ticks(u)) / 10
}
#[cfg(not(windows))]
fn cpu() -> u64 {
    0
}

pub(crate) enum Phase {
    Database,
    Journal,
    Filesystem,
    Preview,
}
pub(crate) struct Span(Instant, Phase, u128);
pub(crate) fn span(phase: Phase) -> Option<Span> {
    STATE.get().map(|s| Span(Instant::now(), phase, s.journal))
}
impl Drop for Span {
    fn drop(&mut self) {
        if let Some(mut s) = STATE.get() {
            let us = self.0.elapsed().as_micros();
            match self.1 {
                Phase::Database => s.database += us,
                Phase::Journal => s.journal += us,
                Phase::Filesystem => s.filesystem += us.saturating_sub(s.journal - self.2),
                Phase::Preview => s.preview += us,
            }
            STATE.set(Some(s));
        }
    }
}
fn wall() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros()
}
pub(crate) struct Sample(Instant, u128, u64, State, Option<usize>);
pub(crate) fn batch(phase: &'static str, batch: usize) -> Sample {
    let state = State {
        phase,
        batch,
        ..State::default()
    };
    STATE.set(Some(state));
    Sample(Instant::now(), wall(), cpu(), state, None)
}
pub(crate) fn item(index: usize) -> Option<Sample> {
    STATE
        .get()
        .map(|s| Sample(Instant::now(), wall(), cpu(), s, Some(index)))
}
impl Sample {
    pub(crate) fn report(&self, retries: usize) {
        let s = STATE.get().unwrap();
        let delta = self.0.elapsed().as_micros();
        let end = wall();
        let usage = if cfg!(windows) {
            (cpu() - self.2).to_string()
        } else {
            "NA".into()
        };
        let item = self
            .4
            .map(|i| i.to_string())
            .unwrap_or_else(|| "batch".into());
        println!(
            "S06PROFILE,{},{},{item},{},{end},{delta},{usage},0,{},{},{},{},{retries}",
            s.phase,
            s.batch,
            self.1,
            s.database - self.3.database,
            s.filesystem - self.3.filesystem,
            s.journal - self.3.journal,
            s.preview - self.3.preview
        );
    }
}
impl Drop for Sample {
    fn drop(&mut self) {
        if self.4.is_none() {
            STATE.set(None);
        } else if self.0.elapsed().as_millis() >= 100 {
            self.report(0);
        }
    }
}
