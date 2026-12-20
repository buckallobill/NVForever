use super::*;
use std::sync::mpsc::channel;
use std::time::Duration;

#[test]
fn synchronous_consumer_joins_a_pending_read_without_reopening_the_file() {
    let pool = bevy::tasks::TaskPoolBuilder::new().num_threads(1).build();
    let (started, running) = channel();
    let (release, blocked) = channel();
    let key = "meshes\\characters\\_male\\mtidle.kf";
    let mut parts = ActorParts::default();
    parts.clip_reads.insert(key.to_owned(), pool.spawn(async move {
        started.send(()).unwrap();
        blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        Err(ABSENT.to_owned())
    }));
    running.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!parts.prefetched_clip_ready(key));
    assert!(parts.clip_reads.contains_key(key));

    let (joining, consumer_started) = channel();
    let (finished, consumer_finished) = channel();
    let parts = std::thread::scope(|scope| {
        let consumer = scope.spawn(move || {
            joining.send(()).unwrap();
            let clip = parts.resolve_clip(key.to_owned(), |_| panic!("a second read was started"));
            finished.send(()).unwrap();
            assert!(clip.is_none());
            parts
        });
        consumer_started.recv_timeout(Duration::from_secs(5)).unwrap();
        let early = consumer_finished.recv_timeout(Duration::from_millis(50));
        release.send(()).unwrap();
        assert_eq!(early, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
        consumer.join().unwrap()
    });
    let mut parts = parts;
    assert!(parts.prefetched_clip_ready(key), "a failed read is settled");
    assert!(!parts.clip_reads.contains_key(key));
    assert!(parts.resolve_clip(key.to_owned(), |_| panic!("settled failures are cached")).is_none());
}
