//! Optimisation screen: Cancel never makes the window wait for the worker, and the world is only
//! given back once the worker has really stopped.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use super::*;

fn screen(progress: Arc<rc_sim::storage::Optimize>, work: impl FnOnce() + Send + 'static) -> Optimizing {
    Optimizing {
        panel: Panel::default(),
        size: (-1, -1),
        title: String::new(),
        progress,
        thread: Some(std::thread::spawn(work)),
        texts: OptimizeTexts::default(),
    }
}

/// Cancel with a worker still busy: the call returns with the screen kept, as often as it is
/// pressed; the end of the worker brings the list back. Waiting for the worker (which only stops
/// when told to, or after a minute) would give the list back at once.
#[test]
fn cancel_keeps_the_screen_until_the_worker_stops() {
    let (stop, stopped) = mpsc::channel::<()>();
    let progress = Arc::<rc_sim::storage::Optimize>::default();
    let mut o = screen(progress.clone(), move || {
        let _ = stopped.recv_timeout(Duration::from_secs(60));
    });
    assert!(o.tick().is_empty(), "working");
    assert!(o.cancel().is_empty(), "the worker has not stopped: no list yet");
    assert!(progress.cancel.load(Ordering::Acquire), "told to stop");
    assert!(o.cancel().is_empty() && o.tick().is_empty());
    stop.send(()).unwrap();
    let msgs = loop {
        let msgs = o.tick();
        if !msgs.is_empty() {
            break msgs;
        }
        std::thread::yield_now();
    };
    assert!(matches!(msgs[..], [Msg::ToList]));
    assert!(o.thread.is_none(), "worker joined before the list");
}

/// Screen dropped while the worker runs (window closed): cancelled and waited for, never left
/// writing in a world given back.
#[test]
fn a_dropped_screen_waits_for_its_worker() {
    let progress = Arc::<rc_sim::storage::Optimize>::default();
    let ended = Arc::new(AtomicBool::new(false));
    let (p, e) = (progress.clone(), ended.clone());
    drop(screen(progress, move || {
        while !p.cancel.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        e.store(true, Ordering::Release);
    }));
    assert!(ended.load(Ordering::Acquire));
}
