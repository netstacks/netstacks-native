//! The running reply: bytes in, [`ProviderEvent`]s out, one at a time.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

use super::error::{Cleaner, ProviderError, TimeoutPhase};
use super::framing::{Frame, Framer};
use super::wire::Decoder;
use super::{ProviderEvent, Usage};

/// Characters per token when a provider reports none.
const CHARS_PER_TOKEN: usize = 4;

#[derive(Default)]
struct CancelState {
    flag: AtomicBool,
    wake: Notify,
}

/// Cancels a stream from another task. Dropping the stream cancels it too.
#[derive(Clone)]
pub struct CancelHandle(Arc<CancelState>);

impl CancelHandle {
    /// Stop the request: the connection is closed and the stream's next read
    /// returns [`ProviderError::Cancelled`].
    pub fn cancel(&self) {
        self.0.flag.store(true, Ordering::SeqCst);
        self.0.wake.notify_one();
    }
}

/// A reply being received. Dropping it closes the connection, which cancels the
/// request.
pub struct EventStream {
    response: Option<reqwest::Response>,
    framer: Framer,
    decoder: Box<dyn Decoder>,
    cleaner: Arc<Cleaner>,
    idle: Duration,
    cancel: Arc<CancelState>,
    queue: VecDeque<ProviderEvent>,
    finished: bool,
    usage_seen: bool,
    input_chars: usize,
    output_chars: usize,
}

impl EventStream {
    pub(crate) fn new(
        response: reqwest::Response,
        framer: Framer,
        decoder: Box<dyn Decoder>,
        cleaner: Arc<Cleaner>,
        idle: Duration,
        input_chars: usize,
    ) -> Self {
        Self {
            response: Some(response),
            framer,
            decoder,
            cleaner,
            idle,
            cancel: Arc::default(),
            queue: VecDeque::new(),
            finished: false,
            usage_seen: false,
            input_chars,
            output_chars: 0,
        }
    }

    /// A handle another task can use to cancel this stream.
    #[must_use]
    pub fn cancel_handle(&self) -> CancelHandle {
        CancelHandle(Arc::clone(&self.cancel))
    }

    /// The next event. `None` after [`ProviderEvent::Done`] or an error.
    ///
    /// A usage event is always sent before `Done`: the provider's own counts
    /// when it sent them, otherwise an estimate marked as one.
    pub async fn next(&mut self) -> Option<Result<ProviderEvent, ProviderError>> {
        loop {
            if let Some(event) = self.queue.pop_front() {
                return Some(Ok(event));
            }
            if self.finished {
                return None;
            }
            if let Err(error) = self.pump().await {
                self.finished = true;
                self.response = None;
                return Some(Err(error.cleaned(&self.cleaner)));
            }
        }
    }

    async fn pump(&mut self) -> Result<(), ProviderError> {
        if self.cancel.flag.load(Ordering::SeqCst) {
            return Err(ProviderError::Cancelled);
        }
        let Some(response) = self.response.as_mut() else {
            return Err(ProviderError::Cancelled);
        };
        let cancel = Arc::clone(&self.cancel);
        let read = tokio::select! {
            () = cancel.wake.notified() => return Err(ProviderError::Cancelled),
            read = tokio::time::timeout(self.idle, response.chunk()) => read,
        };
        match read {
            Err(_) => Err(ProviderError::Timeout {
                phase: TimeoutPhase::Idle,
            }),
            Ok(Err(error)) => Err(super::http::network_error(&error)),
            Ok(Ok(Some(bytes))) => {
                let frames = self.framer.push(&bytes)?;
                self.decode(&frames)
            }
            Ok(Ok(None)) => {
                let frames = self.framer.finish();
                self.decode(&frames)?;
                if self.finished {
                    Ok(())
                } else {
                    let partial = self.framer.has_partial_event();
                    let events = self.decoder.end_without_terminator().map_err(|error| {
                        if partial {
                            ProviderError::malformed("the stream ended in the middle of an event")
                        } else {
                            error
                        }
                    })?;
                    self.accept(events);
                    Ok(())
                }
            }
        }
    }

    fn decode(&mut self, frames: &[Frame]) -> Result<(), ProviderError> {
        for frame in frames {
            if self.finished {
                break;
            }
            let events = self.decoder.frame(frame)?;
            self.accept(events);
        }
        Ok(())
    }

    fn accept(&mut self, events: Vec<ProviderEvent>) {
        for event in events {
            match &event {
                ProviderEvent::Usage(_) => self.usage_seen = true,
                ProviderEvent::Text(text) | ProviderEvent::Reasoning(text) => {
                    self.output_chars += text.chars().count();
                }
                ProviderEvent::Done => {
                    if !self.usage_seen {
                        self.queue.push_back(ProviderEvent::Usage(Usage {
                            input: tokens(self.input_chars),
                            output: tokens(self.output_chars),
                            estimated: true,
                        }));
                    }
                    self.queue.push_back(event);
                    self.finished = true;
                    self.response = None;
                    return;
                }
                ProviderEvent::Proposal(_) => {}
            }
            self.queue.push_back(event);
        }
    }
}

fn tokens(chars: usize) -> u64 {
    u64::try_from(chars.div_ceil(CHARS_PER_TOKEN)).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_estimate_is_four_characters_to_the_token_rounded_up() {
        assert_eq!(tokens(0), 0);
        assert_eq!(tokens(1), 1);
        assert_eq!(tokens(4), 1);
        assert_eq!(tokens(5), 2);
    }
}
