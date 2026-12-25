use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// 克隆共享同一取消状态，取消后不可复位。
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[test]
fn clones_share_cancellation_across_threads() {
    let token = CancelToken::new();
    let worker = token.clone();
    assert!(!worker.is_cancelled());
    assert!(std::thread::spawn(move || worker.cancel()).join().is_ok());
    assert!(token.is_cancelled());
    assert!(!CancelToken::default().is_cancelled());
}
