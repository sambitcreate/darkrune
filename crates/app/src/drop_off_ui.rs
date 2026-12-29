//! Off-UI-thread drop queue for multi-megabyte buffers (`Arc<LinearImage>`, `Vec<...>`).
//!
//! Dropping large `rgba16f` pixel buffers synchronously on the UI thread—or worse, while
//! holding `prefetch_cache.lock()`—can stall 120 Hz frames on allocator `munmap` / `free`.
//! Sending evicted buffers to a single lightweight background thread keeps UI frame pacing
//! smooth and lock hold times minimal.

use std::any::Any;
use std::sync::{OnceLock, mpsc};

fn drop_sender() -> &'static mpsc::Sender<Box<dyn Any + Send + 'static>> {
    static TX: OnceLock<mpsc::Sender<Box<dyn Any + Send + 'static>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Box<dyn Any + Send + 'static>>();
        let _ = std::thread::Builder::new()
            .name("darkrune-drop".to_owned())
            .spawn(move || {
                while let Ok(item) = rx.recv() {
                    drop(item);
                }
            });
        tx
    })
}

/// Hands `value` to a background thread to be dropped off the UI thread.
///
/// Falls back to dropping inline if `T` does not need drop or if the background
/// worker could not be started (e.g. during process teardown).
#[inline]
pub(crate) fn drop_off_ui<T: Send + 'static>(value: T) {
    if !std::mem::needs_drop::<T>() {
        return;
    }
    if let Err(err) = drop_sender().send(Box::new(value)) {
        drop(err.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    struct DropProbe {
        caller: ThreadId,
        dropped_off_caller: Arc<AtomicBool>,
        done: Arc<AtomicBool>,
    }

    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.dropped_off_caller
                .store(std::thread::current().id() != self.caller, Ordering::SeqCst);
            self.done.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn drops_value_on_background_thread() {
        let dropped_off_caller = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let probe = DropProbe {
            caller: std::thread::current().id(),
            dropped_off_caller: Arc::clone(&dropped_off_caller),
            done: Arc::clone(&done),
        };
        drop_off_ui(probe);

        let deadline = Instant::now() + Duration::from_secs(2);
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done.load(Ordering::SeqCst), "probe was not dropped in time");
        assert!(
            dropped_off_caller.load(Ordering::SeqCst),
            "probe was dropped on caller thread instead of background drop thread"
        );
    }
}
