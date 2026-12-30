//! Blocking work off the window's thread.

use futures::channel::oneshot;

/// Runs `work` on a thread of its own. A server that never answers so holds up neither the
/// window nor its closing. `None` if the work panicked.
pub async fn run<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (sender, receiver) = oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("fubako-work".into())
        .spawn(move || {
            // Nobody waits any more when the receiver is gone.
            let _ = sender.send(work());
        });
    if let Err(error) = spawned {
        tracing::error!(%error, "no thread for background work");
    }
    receiver.await.ok()
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn work_comes_back_unless_it_panics() {
        assert_eq!(super::run(|| 1 + 1).await, Some(2));
        assert_eq!(super::run(|| -> u8 { panic!("on purpose") }).await, None);
    }
}
