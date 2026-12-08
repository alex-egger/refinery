//! Typed terminal outcomes for delegated workers.
//!
//! Cancellation is an explicit variant: it is never inferred from error text, so a failed worker
//! whose error happens to mention "cancel" is still recorded and escalated as a failure.

/// Terminal result produced by a worker run, shared by the subagent registry and Convoy completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkerOutcome {
	/// The worker finished successfully with this output.
	Completed(String),
	/// The worker failed with this error.
	Failed(String),
	/// The worker was cancelled through an explicit cancellation signal.
	Cancelled,
}

/// Failure returned by the execution inner loop before the terminal transition is published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkerFailure {
	/// Ordinary execution failure (LLM error, semaphore error, and so on).
	Failed(String),
	/// Explicit cancellation observed on the typed control channel.
	Cancelled,
}

impl From<WorkerFailure> for WorkerOutcome {
	fn from(failure: WorkerFailure) -> Self {
		match failure {
			WorkerFailure::Failed(error) => Self::Failed(error),
			WorkerFailure::Cancelled => Self::Cancelled,
		}
	}
}
