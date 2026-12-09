use super::*;

#[tokio::test]
async fn interactive_session_scope_is_task_local_and_inherits_into_spawns() {
	assert_eq!(current_interactive_session(), None);

	with_interactive_session(71, async {
		assert_eq!(current_interactive_session(), Some(71));

		let inherited = spawn_with_interactive_session(current_interactive_session(), async {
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
