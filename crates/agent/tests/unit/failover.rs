use std::sync::atomic::AtomicU32;

use adk_rust::{ErrorCategory, ErrorComponent, LlmResponse};
use futures::channel::mpsc;
use futures::executor::block_on;

use super::*;

/// Fails every call with `status`, or answers when it's `None`. `in_stream` sends the
/// failure as the stream's first item, the way DeepSeek's client does.
struct Fake {
    status: Option<u16>,
    in_stream: bool,
    calls: AtomicU32,
}

fn fake(status: Option<u16>, in_stream: bool) -> Arc<Fake> {
    Arc::new(Fake { status, in_stream, calls: AtomicU32::new(0) })
}

fn error(status: u16, message: &str) -> AdkError {
    AdkError::new(ErrorComponent::Model, ErrorCategory::Internal, "model.test", message)
        .with_upstream_status(status)
}

#[async_trait]
impl Llm for Fake {
    fn name(&self) -> &str {
        "fake"
    }

    async fn generate_content(&self, _: LlmRequest, _: bool) -> Result<LlmResponseStream> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        match self.status {
            Some(s) if self.in_stream => {
                Ok(Box::pin(stream::iter([Err(error(s, "failed")), Ok(LlmResponse::default())])))
            }
            Some(s) => Err(error(s, "failed")),
            None => Ok(Box::pin(stream::iter([Ok(LlmResponse::default())]))),
        }
    }
}

fn request() -> LlmRequest {
    LlmRequest {
        model: "m".into(),
        contents: vec![],
        config: None,
        tools: Default::default(),
        previous_response_id: None,
    }
}

fn failover(fakes: &[(&str, Arc<Fake>)]) -> (Failover, mpsc::UnboundedReceiver<Update>) {
    let (tx, rx) = mpsc::unbounded();
    let keys = fakes.iter().map(|(n, f)| (n.to_string(), f.clone() as Arc<dyn Llm>)).collect();
    (Failover::new(keys, tx), rx)
}

fn updates(rx: &mut mpsc::UnboundedReceiver<Update>) -> Vec<Update> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

#[test]
fn out_of_credit_key_hands_over_to_the_next_and_the_turn_stays_there() {
    let (first, second) = (fake(Some(402), false), fake(None, false));
    let (llm, mut rx) = failover(&[("Personal", first.clone()), ("Work", second.clone())]);
    let replies = block_on(async {
        llm.generate_content(request(), true).await.unwrap().collect::<Vec<_>>().await
    });
    assert!(replies.iter().all(|r| r.is_ok()));
    let got = updates(&mut rx);
    assert_eq!(
        got[0],
        Update::KeyFailed { name: "Personal".into(), failure: KeyFailure::OutOfCredit }
    );
    assert!(matches!(&got[1], Update::Notice(n) if n.text.contains("Switched to \"Work\"")));
    // the next call of the same turn starts on the key that worked
    let _ = block_on(llm.generate_content(request(), true)).unwrap();
    assert_eq!(first.calls.load(Ordering::Relaxed), 1);
    assert_eq!(second.calls.load(Ordering::Relaxed), 2);
}

#[test]
fn a_failure_inside_the_stream_also_hands_over() {
    let (first, second) = (fake(Some(429), true), fake(None, false));
    let (llm, mut rx) = failover(&[("A", first), ("B", second.clone())]);
    let replies = block_on(async {
        llm.generate_content(request(), true).await.unwrap().collect::<Vec<_>>().await
    });
    assert_eq!(replies.len(), 1);
    assert!(replies[0].is_ok());
    assert_eq!(second.calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        updates(&mut rx)[0],
        Update::KeyFailed { name: "A".into(), failure: KeyFailure::RateLimited }
    );
}

#[test]
fn the_last_keys_failure_reaches_the_caller() {
    let (llm, mut rx) = failover(&[("A", fake(Some(401), false)), ("B", fake(Some(402), false))]);
    let err = block_on(llm.generate_content(request(), true)).err().unwrap();
    assert_eq!(err.details.upstream_status_code, Some(402));
    let failed: Vec<_> = updates(&mut rx)
        .into_iter()
        .filter_map(|u| match u {
            Update::KeyFailed { name, failure } => Some((name, failure)),
            _ => None,
        })
        .collect();
    assert_eq!(failed, [("A".into(), KeyFailure::Rejected), ("B".into(), KeyFailure::OutOfCredit)]);
}

#[test]
fn other_errors_do_not_switch_keys() {
    let second = fake(None, false);
    let (llm, mut rx) = failover(&[("A", fake(Some(500), false)), ("B", second.clone())]);
    assert!(block_on(llm.generate_content(request(), true)).is_err());
    assert_eq!(second.calls.load(Ordering::Relaxed), 0);
    assert!(updates(&mut rx).is_empty());
}

#[test]
fn only_openrouters_key_limit_403_counts_as_the_keys_fault() {
    assert_eq!(key_failure(&error(403, "Key limit exceeded")), Some(KeyFailure::OutOfCredit));
    assert_eq!(key_failure(&error(403, "Input was flagged by moderation")), None);
    assert_eq!(key_failure(&error(400, "bad request")), None);
}
