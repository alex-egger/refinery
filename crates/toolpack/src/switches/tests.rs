//! Tests for the offer-list switches.

use refinery_base::{ModelSpec, OrchestratorMode, SwarmConfig};

use super::{ToolSwitches, apply, set, validate_names};
use crate::root_set;

// The installed switches are process state, and the list-building tests of `root_set` run in
// this same binary; every test here and every list test there takes the one lock, so no list is
// ever built under another test's switches.
use crate::LIST_TESTS as SERIES;

/// Takes the switches a test installed out again when it ends, by success or by a panic, so the
/// next test starts from none.
struct UninstallOnDrop;

impl Drop for UninstallOnDrop {
	fn drop(&mut self) {
		set(None);
	}
}

fn switches(leave_out: &[&str], keep_only: Option<&[&str]>) -> ToolSwitches {
	let owned = |names: &[&str]| {
		names
			.iter()
			.map(|name| name.to_string())
			.collect::<Vec<_>>()
	};
	// An empty side is no switch at all, not an empty list: carrying both sides is an error,
	// so a test that names only one side must pass the other as absent.
	let leave_out = (!leave_out.is_empty()).then(|| owned(leave_out));
	ToolSwitches::new(leave_out.as_deref(), keep_only.map(owned).as_deref())
		.expect("valid switches")
}

#[test]
fn a_left_out_tool_is_absent_from_every_offer_list_of_the_run() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let _uninstall = UninstallOnDrop;
	set(Some(switches(&["grep", "web_fetch"], None)));
	let swarm = SwarmConfig::default();

	// The root's list, for a hosted lead model and for the model on this machine alike.
	for model in [ModelSpec::Glm, ModelSpec::Local] {
		let tools =
			root_set::root_tools(OrchestratorMode::Standard, &swarm, &[], &model, true, true);
		assert!(
			!tools.contains(&"grep".to_string()),
			"{model} was still offered grep"
		);
		assert!(
			!tools.contains(&"web_fetch".to_string()),
			"{model} was still offered web_fetch"
		);
		assert!(
			tools.contains(&"read_file".to_string()),
			"{model} lost a tool no switch named"
		);
	}
	set(None);

	// With nothing installed, every list is what it was before.
	let tools = root_set::root_tools(
		OrchestratorMode::Standard,
		&swarm,
		&[],
		&ModelSpec::Glm,
		true,
		true,
	);
	assert!(tools.contains(&"grep".to_string()));
	assert!(tools.contains(&"web_fetch".to_string()));
}

#[test]
fn keep_only_offers_exactly_the_tools_the_run_named() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let _uninstall = UninstallOnDrop;
	set(Some(switches(
		&[],
		Some(&["read_file", "write_file", "patch_lines", "cargo_verify"]),
	)));
	let tools = root_set::root_tools(
		OrchestratorMode::Standard,
		&SwarmConfig::default(),
		&[],
		&ModelSpec::Glm,
		true,
		true,
	);
	assert_eq!(
		tools,
		vec![
			"read_file".to_string(),
			"write_file".to_string(),
			"patch_lines".to_string(),
			"cargo_verify".to_string(),
		]
	);
	set(None);
}

#[test]
fn applying_the_same_switches_twice_is_the_same_subtraction() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let _uninstall = UninstallOnDrop;
	set(Some(switches(&["grep"], None)));
	let once = apply(vec!["grep".to_string(), "read_file".to_string()]);
	assert_eq!(once, vec!["read_file".to_string()]);
	let twice = apply(once.clone());
	assert_eq!(twice, once);
	// The same holds for keep_only: a list that has already been narrowed narrows to itself,
	// which is what lets two funneling builders both apply without arguing.
	set(Some(switches(&[], Some(&["read_file", "write_file"]))));
	let kept = apply(vec!["read_file".to_string(), "grep".to_string()]);
	assert_eq!(kept, vec!["read_file".to_string()]);
	let kept_again = apply(kept.clone());
	assert_eq!(kept_again, kept);
	set(None);
}

#[test]
fn a_switch_that_names_no_native_tool_is_an_error_not_a_silent_offer() {
	let error = validate_names("leave_out", &["grep".to_string(), "not_a_tool".to_string()])
		.unwrap_err();
	assert!(error.to_string().contains("not_a_tool"), "{error}");

	assert!(ToolSwitches::new(Some(&["nope".to_string()]), None).is_err());
	let both = ToolSwitches::new(Some(&["grep".to_string()]), Some(&["grep".to_string()]));
	assert!(both.is_err());
	let nothing = ToolSwitches::new(None, Some(&[]));
	assert!(nothing.is_err());
}
