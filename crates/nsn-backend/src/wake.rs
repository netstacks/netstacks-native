//! Repaint wake-ups from session tasks to the UI.
//!
//! A session task calls [`WakeHub::wake`] after it fed output to its terminal
//! model. The UI registers one callback per live session; the callback only
//! queues work for the UI thread (`docs/01` §5), so it is cheap and never blocks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use nsn_core::SessionId;

type Callback = Arc<dyn Fn() + Send + Sync>;

/// Routes a session's wake-ups to the UI callback registered for it.
#[derive(Default)]
pub struct WakeHub {
    callbacks: Mutex<HashMap<SessionId, Callback>>,
}

impl WakeHub {
    /// An empty hub.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register `callback` for `session`, replacing any earlier one.
    ///
    /// The callback runs on the session task's thread. It is called once
    /// immediately, so output fed before registration is not missed. Dropping
    /// the returned guard unregisters it.
    #[must_use]
    pub fn register(
        self: &Arc<Self>,
        session: SessionId,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> WakeRegistration {
        let callback: Callback = Arc::new(callback);
        self.callbacks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session.clone(), Arc::clone(&callback));
        callback();
        WakeRegistration {
            hub: Arc::clone(self),
            session,
        }
    }

    /// Ask the UI to repaint `session`. A session with no callback is ignored.
    pub fn wake(&self, session: &SessionId) {
        let callback = self
            .callbacks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(session)
            .cloned();
        if let Some(callback) = callback {
            callback();
        }
    }
}

/// Keeps a session's wake callback registered until dropped.
pub struct WakeRegistration {
    hub: Arc<WakeHub>,
    session: SessionId,
}

impl Drop for WakeRegistration {
    fn drop(&mut self) {
        self.hub
            .callbacks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.session);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn registered_callbacks_run_once_at_registration_and_on_each_wake() {
        let hub = Arc::new(WakeHub::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let id = SessionId::new("s1");
        let registration = hub.register(id.clone(), {
            let calls = Arc::clone(&calls);
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        hub.wake(&id);
        hub.wake(&SessionId::new("other"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        drop(registration);
        hub.wake(&id);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
