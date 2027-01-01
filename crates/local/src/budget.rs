//! Scope a cooperative deadline to one read-only worker. Never interrupt writes.
use std::{
    cell::OnceCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
thread_local! {
 static WINDOW: OnceCell<(Instant, Arc<AtomicBool>)> = const { OnceCell::new() };
}
pub fn install(deadline: Instant, cancelled: Arc<AtomicBool>) {
    WINDOW.with(|w| {
        let _ = w.set((deadline, cancelled));
    });
}
pub fn expired() -> bool {
    WINDOW.with(|w| {
        w.get()
            .is_some_and(|(end, flag)| flag.load(Ordering::Relaxed) || Instant::now() >= *end)
    })
}
