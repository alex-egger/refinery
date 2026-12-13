use super::*;

#[test]
fn external_source_edit_makes_verification_stale() {
	let root =
		std::env::temp_dir().join(format!("agent-loop-status-rev-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&root);
	std::fs::create_dir_all(root.join("src")).unwrap();
	std::fs::write(
		root.join("Cargo.toml"),
		"[package]\nname='status-rev'\nversion='0.1.0'\n",
	)
	.unwrap();
	std::fs::create_dir_all(root.join("crates/base")).unwrap();
	std::fs::write(root.join("crates/base/build.rs"), "fn main() {}\n").unwrap();
	std::fs::write(root.join("src/lib.rs"), "pub fn before() {}\n").unwrap();
	let tracker = VerificationTracker::new();
	let verified = refinery_base::build_info::source_revision_at(&root).unwrap();
	assert!(tracker.record_full_verify_for_gen(0, Some(verified.clone())));
	assert_eq!(
		verification_status(&tracker, Some(&verified)).state,
		"current"
	);
	std::fs::write(root.join("src/lib.rs"), "pub fn after() {}\n").unwrap();
	let current = refinery_base::build_info::source_revision_at(&root).unwrap();
	let view = verification_status(&tracker, Some(&current));
	assert_eq!(view.state, "stale");
	assert_eq!(view.current_matches, Some(false));
	assert_eq!(
		view.verified_source_revision.as_deref(),
		Some(verified.fingerprint.as_str())
	);
	let _ = std::fs::remove_dir_all(root);
}
#[test]
fn status_view_distinguishes_uncommitted_from_unverified_main() {
	let facts = HostGitFacts {
		branch: Some("main".into()),
		head_sha: Some("abc123".into()),
		porcelain: Some(" M src/main.rs\n?? scratch.txt\n".into()),
		landed_verified: false,
	};
	let view = status_view(&facts, &[], ConvoyActionCounts::default(), true);
	assert_eq!(view.host.landing_state, "present_but_uncommitted");
	assert_eq!(view.host.dirty, Some(true));
	assert_eq!(view.host.changed_paths, vec!["src/main.rs"]);
	assert_eq!(view.host.untracked_paths, vec!["scratch.txt"]);
	assert!(view.recommended_next_action.contains("Commit or stash"));

	let clean = HostGitFacts {
		porcelain: Some(String::new()),
		..facts
	};
	let view = status_view(&clean, &[], ConvoyActionCounts::default(), true);
	assert_eq!(view.host.landing_state, "clean_main_unverified");
	assert!(view.host.clean_verified);
}

#[test]
fn status_json_is_compact_and_full_keeps_paths() {
	let facts = HostGitFacts {
		branch: Some("feature".into()),
		head_sha: Some("deadbeefcafe".into()),
		porcelain: Some(" M one\n M two\n?? three\n".into()),
		landed_verified: true,
	};
	let compact = status_view(&facts, &[], ConvoyActionCounts::default(), true);
	let json = serde_json::to_string(&compact).expect("compact status JSON");
	assert!(json.contains("\"view\":\"compact\""), "{json}");
	assert!(json.contains("\"build\""), "{json}");
	assert!(json.contains("\"restart_required\""), "{json}");
	assert_eq!(compact.build.native_tool_count, NATIVE_TOOL_COUNT);
	assert!(
		compact
			.build
			.current_input_count
			.is_some_and(|count| count > 0)
	);
	let human = render_status_human(&compact);
	assert!(human.contains("Build: state="), "{human}");
	assert!(!json.contains("worktree_entries"), "{json}");
	assert!(!json.contains("\"landed\""), "{json}");
	let full = status_view(&facts, &[], ConvoyActionCounts::default(), false);
	let full_json = serde_json::to_string(&full).expect("full status JSON");
	assert!(full_json.contains("worktree_entries"), "{full_json}");
	assert!(full_json.contains("\"view\":\"full\""));
}
