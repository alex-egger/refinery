//! The tag of the interactive session an async task came from.

tokio::task_local! {
	/// Interactive TUI session that originated the current async task, when one is attached.
	///
	/// Kept intentionally separate from `TASK_WORKSPACE_CTX`: worktree lineage and interactive
	/// session attribution have independent lifetimes, and legacy callers remain unattributed.
	/// The value is an `Option` so an explicit `None` scope can suppress inheritance from a parent.
	pub(crate) static INTERACTIVE_SESSION: Option<u64>;
}

/// Interactive session that originated the calling task, if it was spawned under a session scope.
#[inline]
pub fn current_interactive_session() -> Option<u64> {
	INTERACTIVE_SESSION
		.try_with(|session| *session)
		.ok()
		.flatten()
}

/// Execute `fut` with `session` as its interactive origin.
///
/// Callers must propagate the context into spawned work; this helper is retained for
/// focused legacy-attribution tests.
#[cfg(any(test, feature = "test-support"))]
pub async fn with_interactive_session<F, T>(session: u64, fut: F) -> T
where
	F: std::future::Future<Output = T>,
{
	INTERACTIVE_SESSION.scope(Some(session), fut).await
}
/// Run `future` with an explicit optional interactive origin, suppressing inherited attribution.
pub async fn with_optional_interactive_session<F, T>(session: Option<u64>, future: F) -> T
where
	F: std::future::Future<Output = T>,
{
	INTERACTIVE_SESSION.scope(session, future).await
}

/// Synchronous counterpart to [`with_optional_interactive_session`].
pub fn with_optional_interactive_session_sync<F, R>(session: Option<u64>, f: F) -> R
where
	F: FnOnce() -> R,
{
	INTERACTIVE_SESSION.sync_scope(session, f)
}
#[cfg(any(test, feature = "test-support"))]
/// Spawn `future` on Tokio with exactly `session` as its interactive origin.
///
/// A `None` session is scoped explicitly: otherwise Tokio would copy a parent task's session
/// into the child, turning a legacy unattributed task into an attributed one.
pub fn spawn_with_interactive_session<F>(
	session: Option<u64>,
	future: F,
) -> tokio::task::JoinHandle<F::Output>
where
	F: std::future::Future + Send + 'static,
	F::Output: Send + 'static,
{
	tokio::spawn(async move { INTERACTIVE_SESSION.scope(session, future).await })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn interactive_session_scope_is_task_local_and_inherits_into_spawns() {
		assert_eq!(current_interactive_session(), None);

		with_interactive_session(71, async {
			assert_eq!(current_interactive_session(), Some(71));

			let inherited =
				spawn_with_interactive_session(current_interactive_session(), async {
					current_interactive_session()
				})
				.await
				.expect("child task");
			assert_eq!(inherited, Some(71));

			// An explicit None must not pick up the parent's session by Tokio propagation.
			let unattributed =
				spawn_with_interactive_session(None, async { current_interactive_session() })
					.await
					.expect("unattributed child task");
			assert_eq!(unattributed, None);
		})
		.await;

		assert_eq!(current_interactive_session(), None);
	}
}
