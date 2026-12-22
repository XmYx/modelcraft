//! Opening GPUs from several threads at the same moment. A file of its own, so its process has not
//! touched the graphics drivers before: the first load is the one that used to crash.

use std::sync::{Arc, Barrier};

use opengrid::gpu::Gpu;

#[test]
fn several_threads_open_a_gpu_at_the_same_moment() {
    const THREADS: usize = 6;
    let start = Arc::new(Barrier::new(THREADS));
    let threads: Vec<_> = (0..THREADS)
        .map(|_| {
            let start = start.clone();
            std::thread::spawn(move || {
                start.wait();
                Gpu::new().map(|gpu| gpu.adapter)
            })
        })
        .collect();
    let opened: Vec<Option<String>> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    if opened.iter().all(Option::is_none) {
        eprintln!("no GPU adapter on this machine: every thread got the CPU answer");
        return;
    }
    eprintln!("opened {opened:?}");
    assert!(opened.iter().all(|one| one == &opened[0]), "every thread gets the same adapter: {opened:?}");
}
