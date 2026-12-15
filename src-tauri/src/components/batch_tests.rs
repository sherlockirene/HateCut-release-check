use super::*;
use std::sync::{
    Barrier,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn downloads_four_at_a_time_and_commits_in_queue_order() {
    let started = AtomicUsize::new(0);
    let running = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let first_four = Barrier::new(4);
    let mut committed = Vec::new();
    ordered_downloads(
        vec![0, 1, 2, 3, 4, 5],
        |job| {
            let n = running.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(n, Ordering::SeqCst);
            if started.fetch_add(1, Ordering::SeqCst) < 4 {
                first_four.wait();
            }
            running.fetch_sub(1, Ordering::SeqCst);
            job
        },
        |job| committed.push(job),
    );
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    assert_eq!(committed, vec![0, 1, 2, 3, 4, 5]);
}
