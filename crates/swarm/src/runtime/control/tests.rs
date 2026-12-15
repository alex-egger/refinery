use super::*;
use refinery_base::Error;

#[test]
fn absent_state_is_running_and_pause_resume_status_is_per_convoy() {
	let first = "supervisor-test-default-first";
	let second = "supervisor-test-default-second";
	assert_eq!(
		convoy_supervisor_status(first),
		ConvoySupervisorState::Running
	);
	assert_eq!(
		convoy_supervisor_status(second),
		ConvoySupervisorState::Running
	);

	assert_eq!(
		pause_convoy(first).expect("pause"),
		ConvoySupervisorState::Paused
	);
	assert_eq!(
		convoy_supervisor_status(first),
		ConvoySupervisorState::Paused
	);
	assert_eq!(
		convoy_supervisor_status(second),
		ConvoySupervisorState::Running
	);

	assert_eq!(
		resume_convoy(first).expect("resume"),
		ConvoySupervisorState::Running
	);
	assert_eq!(
		convoy_supervisor_status(first),
		ConvoySupervisorState::Running
	);
}

#[test]
fn paused_automatic_claim_and_refinery_admission_are_rejected() {
	let id = "supervisor-test-paused-gates";
	pause_convoy(id).expect("pause");
	let claimed = claim_automatic(id, || -> Result<(), Error> {
		panic!("a paused automatic claim must not call the Convoy store")
	})
	.expect("paused claim is not an error");
	assert!(claimed.is_none());
	assert!(begin_automatic_refinery(id).is_none());

	resume_convoy(id).expect("resume");
	let admitted = begin_automatic_refinery(id).expect("running Refinery admission");
	pause_convoy(id).expect("pause");
	drop(admitted);
	assert!(begin_automatic_refinery(id).is_none());
	resume_convoy(id).expect("resume");
}

#[tokio::test]
async fn advancement_lock_is_per_convoy_and_exclusive() {
	let first = advancement_lock("supervisor-test-lock-first");
	let second = advancement_lock("supervisor-test-lock-second");
	let _first_guard = first.lock().await;
	assert!(first.try_lock().is_err());
	assert!(second.try_lock().is_ok());
}
