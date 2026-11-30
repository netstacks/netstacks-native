//! A wake-up channel from non-UI code into a GPUI view.
//!
//! Sources of events (a session task on the runtime, a vault operation) hold an
//! [`EventSender`]. The view holds the matching [`EventQueue`] and awaits
//! [`EventQueue::next`] inside a `spawn_in` task, so the foreground wakes on
//! every send and never blocks.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll, Waker};

/// Receives the events on the GPUI foreground.
pub struct EventQueue<T> {
    receiver: Receiver<T>,
    waker: Arc<Mutex<Option<Waker>>>,
}

/// Sends events from any thread and wakes the view that owns the queue.
pub struct EventSender<T> {
    sender: mpsc::Sender<T>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl<T> EventSender<T> {
    /// Queue an event and wake the view. Returns false once the view has
    /// dropped its queue.
    pub fn send(&self, event: T) -> bool {
        if self.sender.send(event).is_err() {
            return false;
        }
        if let Some(waker) = self
            .waker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            waker.wake();
        }
        true
    }
}

impl<T> Clone for EventSender<T> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            waker: Arc::clone(&self.waker),
        }
    }
}

impl<T> EventQueue<T> {
    /// A future for the next event; it fails once every sender is gone.
    #[must_use]
    pub fn next(self: &Rc<Self>) -> NextEvent<T> {
        NextEvent(Rc::clone(self))
    }
}

/// The future returned by [`EventQueue::next`].
pub struct NextEvent<T>(Rc<EventQueue<T>>);

impl<T> Future for NextEvent<T> {
    type Output = Result<T, RecvError>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let queue = &self.0;
        match queue.receiver.try_recv() {
            Ok(event) => return Poll::Ready(Ok(event)),
            Err(TryRecvError::Disconnected) => return Poll::Ready(Err(RecvError)),
            Err(TryRecvError::Empty) => {}
        }
        *queue
            .waker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(cx.waker().clone());
        // An event may have arrived between the first check and storing the waker.
        match queue.receiver.try_recv() {
            Ok(event) => Poll::Ready(Ok(event)),
            Err(TryRecvError::Disconnected) => Poll::Ready(Err(RecvError)),
            Err(TryRecvError::Empty) => Poll::Pending,
        }
    }
}

/// A connected sender and queue.
#[must_use]
pub fn event_channel<T>() -> (EventSender<T>, Rc<EventQueue<T>>) {
    let (sender, receiver) = mpsc::channel();
    let waker = Arc::new(Mutex::new(None));
    let queue = Rc::new(EventQueue {
        receiver,
        waker: Arc::clone(&waker),
    });
    (EventSender { sender, waker }, queue)
}

#[cfg(test)]
mod tests {
    use std::task::Wake;

    use super::*;

    struct Counter(std::sync::atomic::AtomicUsize);

    impl Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn a_send_wakes_a_pending_poll_and_the_event_arrives() {
        let (sender, queue) = event_channel::<u8>();
        let counter = Arc::new(Counter(std::sync::atomic::AtomicUsize::new(0)));
        let waker = Waker::from(Arc::clone(&counter));
        let mut cx = TaskContext::from_waker(&waker);
        let mut next = Box::pin(queue.next());
        assert!(next.as_mut().poll(&mut cx).is_pending());
        assert!(sender.send(7));
        assert_eq!(counter.0.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(matches!(next.as_mut().poll(&mut cx), Poll::Ready(Ok(7))));
    }

    #[test]
    fn dropping_every_sender_ends_the_queue_and_dropping_the_queue_fails_sends() {
        let (sender, queue) = event_channel::<u8>();
        let clone = sender.clone();
        drop(sender);
        drop(clone);
        let waker = Waker::noop();
        let mut cx = TaskContext::from_waker(waker);
        let mut next = Box::pin(queue.next());
        assert!(matches!(next.as_mut().poll(&mut cx), Poll::Ready(Err(_))));

        let (sender, queue) = event_channel::<u8>();
        drop(queue);
        assert!(!sender.send(1));
    }
}
