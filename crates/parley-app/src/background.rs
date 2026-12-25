//! Work that outlives the window and ends on Quit.

use std::collections::HashMap;
use std::sync::Arc;

use futures::future::{BoxFuture, join_all};
use iced::task::Handle;

/// Identifies one entry of [`InFlight`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorkId(u64);

/// Abort handles of running tasks, such as streaming replies. Quit aborts them
/// all; closing the window does not touch them.
#[derive(Debug, Default)]
pub struct InFlight {
    next_id: u64,
    handles: HashMap<WorkId, Handle>,
}

impl InFlight {
    /// Registers a task started with [`iced::Task::abortable`].
    pub fn insert(&mut self, handle: Handle) -> WorkId {
        let id = WorkId(self.next_id);
        self.next_id += 1;
        self.handles.insert(id, handle);
        id
    }

    /// Forgets finished work, or takes the handle to abort it.
    pub fn remove(&mut self, id: WorkId) -> Option<Handle> {
        self.handles.remove(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }

    pub fn abort_all(&mut self) {
        for (_, handle) in self.handles.drain() {
            handle.abort();
        }
    }
}

type Hook = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

/// What services do before the process exits, such as stopping child processes.
/// Registered at startup; Quit runs them together and waits for them at most
/// [`crate::app::QUIT_TIMEOUT`].
#[derive(Clone, Default)]
pub struct ShutdownHooks(Vec<Hook>);

impl ShutdownHooks {
    pub fn register(&mut self, hook: impl Fn() -> BoxFuture<'static, ()> + Send + Sync + 'static) {
        self.0.push(Arc::new(hook));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Runs every hook in its own tokio task, so a panic in one does not stop
    /// the others.
    pub async fn run(self) {
        let tasks = self
            .0
            .into_iter()
            .map(|hook| tokio::spawn(async move { hook().await }));
        for error in join_all(tasks).await.into_iter().filter_map(Result::err) {
            tracing::error!(%error, "shutdown hook failed");
        }
    }
}

/// A handle to a task that never ends.
#[cfg(test)]
pub(crate) fn endless_work() -> Handle {
    iced::Task::<()>::future(std::future::pending())
        .abortable()
        .1
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use futures::FutureExt;

    use super::*;

    #[test]
    fn abort_all_leaves_finished_work_alone() {
        let mut work = InFlight::default();
        let (finished, running) = (endless_work(), endless_work());
        let id = work.insert(finished.clone());
        work.insert(running.clone());
        assert!(work.remove(id).is_some());
        assert!(work.remove(id).is_none());
        assert!(!work.is_empty());
        work.abort_all();
        assert!(work.is_empty());
        assert!(running.is_aborted());
        assert!(!finished.is_aborted());
    }

    #[tokio::test]
    async fn every_hook_runs_even_if_one_panics() {
        let ran = Arc::new(AtomicUsize::new(0));
        let mut hooks = ShutdownHooks::default();
        assert!(hooks.is_empty());
        hooks.register(|| async { panic!("test hook") }.boxed());
        for _ in 0..2 {
            let ran = ran.clone();
            hooks.register(move || {
                let ran = ran.clone();
                async move {
                    tokio::task::yield_now().await;
                    ran.fetch_add(1, Ordering::Relaxed);
                }
                .boxed()
            });
        }
        hooks.run().await;
        assert_eq!(ran.load(Ordering::Relaxed), 2);
    }
}
