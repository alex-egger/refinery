use super::*;
use refinery_base::dotenv::Env;

fn test_env() -> Env {
	Env::from_toml_str("personal = \"sk-test\"\nor_url = \"https://example.test/v1\"")
		.expect("minimal env")
}

#[tokio::test]
async fn paused_automatic_refinery_does_not_touch_git_or_the_convoy_store() {
	let id = "supervisor-test-paused-refinery";
	control::pause_convoy(id).expect("pause");
	let outcome = automatic_refinery_after_completion(&test_env(), id)
		.await
		.expect("pause is not a Refinery error");
	assert!(outcome.is_none());
	assert_eq!(
		control::convoy_supervisor_status(id),
		control::ConvoySupervisorState::Paused
	);
	control::resume_convoy(id).expect("resume");
}
