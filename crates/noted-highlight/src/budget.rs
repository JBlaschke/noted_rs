use std::time::{Duration, Instant};
/// A sticky byte allowance with an optional deadline.
#[derive(Debug)]
pub struct Budget {
    left: Option<usize>,
    deadline: Option<Instant>,
}
impl Budget {
    /// Set a byte allowance and a deadline relative to now.
    pub fn new(bytes: usize, time: Duration) -> Self {
        Self {
            left: Some(bytes),
            deadline: Instant::now().checked_add(time),
        }
    }
    /// Set a byte allowance without consulting a clock.
    pub fn bytes(bytes: usize) -> Self {
        Self {
            left: Some(bytes),
            deadline: None,
        }
    }
    /// Charge bytes, permanently refusing further work after a failed charge.
    pub fn take(&mut self, bytes: usize) -> bool {
        self.left = self
            .left
            .filter(|left| *left > 0)
            .and_then(|left| left.checked_sub(bytes))
            .filter(|_| self.deadline.is_none_or(|end| Instant::now() < end));
        self.left.is_some()
    }
}
