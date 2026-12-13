//! Sends each model call with the first of the user's API keys that works. A key
//! that is out of credit, rejected or rate limited hands over to the next one.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use adk_rust::prelude::*;
use adk_rust::{LlmResponseStream, SchemaAdapter};
use aether_core::{KeyFailure, Notice, NoticeKind, Update};
use futures::channel::mpsc::UnboundedSender;
use futures::{StreamExt, stream};

/// One model behind several keys, in the order the user ranked them.
pub(crate) struct Failover {
    keys: Vec<(String, Arc<dyn Llm>)>,
    /// Key in use: a turn that moved on stays on the key that worked.
    current: AtomicUsize,
    tx: UnboundedSender<Update>,
}

impl Failover {
    /// `keys` must not be empty.
    pub(crate) fn new(keys: Vec<(String, Arc<dyn Llm>)>, tx: UnboundedSender<Update>) -> Self {
        Self { keys, current: AtomicUsize::new(0), tx }
    }
}

/// How the provider's answer says the key itself can't be used right now.
pub(crate) fn key_failure(e: &AdkError) -> Option<KeyFailure> {
    match e.details.upstream_status_code? {
        401 => Some(KeyFailure::Rejected),
        402 => Some(KeyFailure::OutOfCredit),
        // OpenRouter also sends 403 for flagged input; only its key limit is the key's fault
        403 if e.message.to_lowercase().contains("limit") => Some(KeyFailure::OutOfCredit),
        429 => Some(KeyFailure::RateLimited),
        _ => None,
    }
}

fn reason(failure: KeyFailure) -> &'static str {
    match failure {
        KeyFailure::OutOfCredit => "is out of credit",
        KeyFailure::RateLimited => "is rate limited",
        KeyFailure::Rejected => "was rejected",
    }
}

#[async_trait]
impl Llm for Failover {
    fn name(&self) -> &str {
        self.keys[0].1.name()
    }

    fn schema_adapter(&self) -> &dyn SchemaAdapter {
        self.keys[0].1.schema_adapter()
    }

    async fn generate_content(&self, req: LlmRequest, stream: bool) -> Result<LlmResponseStream> {
        let mut ix = self.current.load(Ordering::Relaxed).min(self.keys.len() - 1);
        loop {
            let (name, llm) = &self.keys[ix];
            // A key's failure can arrive as the call's error or as the stream's first item.
            let error = match llm.generate_content(req.clone(), stream).await {
                Ok(mut replies) => match replies.next().await {
                    Some(Err(e)) if key_failure(&e).is_some() => e,
                    first => return Ok(Box::pin(stream::iter(first).chain(replies))),
                },
                Err(e) if key_failure(&e).is_some() => e,
                Err(e) => return Err(e),
            };
            let Some(failure) = key_failure(&error) else { return Err(error) };
            let _ = self.tx.unbounded_send(Update::KeyFailed { name: name.clone(), failure });
            let Some((next, _)) = self.keys.get(ix + 1) else { return Err(error) };
            let text = format!("API key \"{name}\" {}. Switched to \"{next}\".", reason(failure));
            let _ = self.tx.unbounded_send(Update::Notice(Notice::new(
                format!("key-switch-{name}"),
                NoticeKind::RateLimit,
                text,
            )));
            ix += 1;
            self.current.store(ix, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/failover.rs"]
mod tests;
