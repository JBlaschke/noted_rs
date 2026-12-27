//! The runner that tests use: a queue of answers and a log of calls; it starts no process.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

use crate::env::audit;
use crate::text::clean_line;
use crate::{CallKind, Cancel, GitCall, GitError, GitOutput, GitRunner};

/// One answer of [`FakeGit`]: what the next call gets, and the progress lines it reports first.
#[derive(Debug, Clone)]
pub struct FakeAnswer {
    /// What the call returns.
    pub result: Result<GitOutput, GitError>,
    /// Lines handed to the `line` callback before the result, as the real runner does (cleaned).
    pub progress: Vec<String>,
    /// When set, the call must be of this kind, else the answer is an error and is not used up.
    pub expect: Option<CallKind>,
}

impl FakeAnswer {
    /// Exit code 0 with this standard output.
    pub fn ok(stdout: &str) -> FakeAnswer {
        FakeAnswer::finished(Some(0), stdout.as_bytes().to_vec(), &[])
    }

    /// This exit code with these lines on standard error and nothing on standard output.
    pub fn code(code: i32, stderr: &[&str]) -> FakeAnswer {
        FakeAnswer::finished(Some(code), Vec::new(), stderr)
    }

    /// A child that a signal ended.
    pub fn signalled(stderr: &[&str]) -> FakeAnswer {
        FakeAnswer::finished(None, Vec::new(), stderr)
    }

    /// A runner error instead of an output.
    pub fn error(error: GitError) -> FakeAnswer {
        FakeAnswer {
            result: Err(error),
            progress: Vec::new(),
            expect: None,
        }
    }

    fn finished(code: Option<i32>, stdout: Vec<u8>, stderr: &[&str]) -> FakeAnswer {
        FakeAnswer {
            result: Ok(GitOutput {
                code,
                stdout,
                stderr_tail: stderr.iter().map(|line| (*line).to_string()).collect(),
            }),
            progress: Vec::new(),
            expect: None,
        }
    }

    /// The same answer with progress lines reported first.
    pub fn with_progress(mut self, lines: &[&str]) -> FakeAnswer {
        self.progress = lines.iter().map(|line| (*line).to_string()).collect();
        self
    }

    /// The same answer, valid for a call of this kind only.
    pub fn expecting(mut self, kind: CallKind) -> FakeAnswer {
        self.expect = Some(kind);
        self
    }
}

#[derive(Debug, Default)]
struct Inner {
    answers: VecDeque<FakeAnswer>,
    calls: Vec<GitCall>,
}

/// A [`GitRunner`] with a queue of answers and a log of the calls it received.
///
/// Every call is logged, then audited (it must be one of C0 to C10, with an environment of the
/// short list; a call that is not is an error and the answer stays), then answered from the
/// front of the queue. A cancelled token gives `Stopped` before anything else is used up.
#[derive(Debug, Default)]
pub struct FakeGit {
    inner: Mutex<Inner>,
}

impl FakeGit {
    /// A runner with no answers: every call is answered `NoAnswer`.
    pub fn new() -> FakeGit {
        FakeGit::default()
    }

    /// A runner with these answers, used in order.
    pub fn with_answers(answers: impl IntoIterator<Item = FakeAnswer>) -> FakeGit {
        let fake = FakeGit::new();
        for answer in answers {
            fake.push(answer);
        }
        fake
    }

    /// Adds an answer at the end of the queue.
    pub fn push(&self, answer: FakeAnswer) {
        self.lock().answers.push_back(answer);
    }

    /// Every call received so far, in order, including a refused one.
    pub fn calls(&self) -> Vec<GitCall> {
        self.lock().calls.clone()
    }

    /// The kinds of the calls received so far, in order.
    pub fn kinds(&self) -> Vec<CallKind> {
        self.lock().calls.iter().map(|call| call.kind).collect()
    }

    /// The number of answers not used yet.
    pub fn unused(&self) -> usize {
        self.lock().answers.len()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl GitRunner for FakeGit {
    fn run(
        &self,
        call: &GitCall,
        cancel: &Cancel,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        let answer = {
            let mut inner = self.lock();
            inner.calls.push(call.clone());
            if let Err(message) = audit(call) {
                return Err(GitError::NotAllowed(message));
            }
            if cancel.is_cancelled() {
                return Err(GitError::Stopped);
            }
            match inner.answers.front() {
                None => return Err(GitError::NoAnswer),
                Some(answer) if answer.expect.is_some_and(|kind| kind != call.kind) => {
                    return Err(GitError::Io(format!(
                        "FakeGit expected {:?}, got {:?}",
                        answer.expect, call.kind
                    )));
                }
                Some(_) => {}
            }
            inner.answers.pop_front()
        };
        let Some(answer) = answer else {
            return Err(GitError::NoAnswer);
        };
        for progress in &answer.progress {
            line(&clean_line(progress));
        }
        answer.result.map(|mut output| {
            output.stderr_tail = output.stderr_tail.iter().map(|l| clean_line(l)).collect();
            output
        })
    }
}
