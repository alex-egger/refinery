use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use refinery_base::Error;
use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

/// One more than the last scratch this process made. The clock a Mac reports is coarser than
/// the nanosecond the name is otherwise built from, so two tests that start in the same tick
/// would share a directory and one test's cleanup would take the other's file with it.
static SCRATCHES: AtomicU64 = AtomicU64::new(0);

struct Scratch(std::path::PathBuf);

impl Scratch {
	fn new() -> Self {
		let unique = SCRATCHES.fetch_add(1, Ordering::Relaxed);
		let dir = std::env::temp_dir().join(format!(
			"refinery-redteam-target-{}-{}-{unique}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.expect("clock")
				.as_nanos()
		));
		std::fs::create_dir_all(&dir).expect("temp dir");
		// The system's own path for it, without Windows' verbatim prefix: a workspace is
		// compared canonicalized.
		Self(refinery_base::paths::canonicalize(&dir).expect("temp dir"))
	}

	fn path(&self) -> &std::path::Path {
		&self.0
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

async fn resolve_in(scratch: &Scratch, arg: &str) -> Result<Target, Error> {
	let mut context = SwarmTaskContext::new_root(1, 4);
	context.root = scratch.path().to_path_buf();
	with_task_workspace(context, async { resolve_target(arg) }).await
}

#[tokio::test]
async fn a_file_of_the_workspace_is_named_by_its_stem() {
	let scratch = Scratch::new();
	std::fs::write(scratch.path().join("design_notes.md"), "the plan\n").unwrap();
	let target = resolve_in(&scratch, "design_notes.md")
		.await
		.expect("file target");
	assert_eq!(target.name(), "design notes");
	assert_eq!(target.slug(), "design-notes");
	assert!(
		target
			.paragraph()
			.contains("`design_notes.md` in this workspace")
	);
	let Target::File { relative, .. } = target else {
		panic!("a file target");
	};
	assert_eq!(relative, "design_notes.md");
}

#[tokio::test]
async fn a_path_that_answers_with_no_file_is_refused_and_a_sentence_is_text() {
	let scratch = Scratch::new();
	let error = resolve_in(&scratch, "docs/missing-plan.md")
		.await
		.expect_err("a missing file is refused");
	assert!(
		error.to_string().contains("no file 'docs/missing-plan.md'"),
		"{error}"
	);
	let target = resolve_in(&scratch, "review the drone plan")
		.await
		.expect("a sentence is text");
	assert_eq!(target.name(), "review the drone plan");
}

#[test]
fn a_path_outside_the_workspace_is_never_taken() {
	let error = resolve_target("/etc/hosts").expect_err("outside is refused");
	assert!(
		error.to_string().contains("no file '/etc/hosts'"),
		"{error}"
	);
}

#[test]
fn a_slug_is_lower_dashes_capped_and_never_empty() {
	assert_eq!(
		slug("Design Notes: API Plan (v2)"),
		"design-notes-api-plan-v2"
	);
	assert_eq!(slug("  "), "target");
	assert_eq!(
		slug("数据"),
		"target",
		"a name of no ascii letters has no slug"
	);
	let long = slug("a very long target name that goes well past forty characters of prose");
	assert!(long.len() <= MAX_SLUG_CHARS, "{long}");
	assert!(long.starts_with("a-very-long"), "{long}");
	assert!(!long.ends_with('-'), "{long}");
}

#[test]
fn a_text_target_is_named_by_its_first_words_and_cut_at_the_cap() {
	assert_eq!(
		name_for_text("launch the satellite early and tell no one about it"),
		"launch the satellite early and tell no one"
	);
	assert_eq!(name_for_text("one"), "one");
	let long = "word ".repeat(4000);
	let name = name_for_text(&long);
	assert!(name.chars().count() <= 61, "{name}");
	let body = cut_chars(&long, MAX_TARGET_TEXT_CHARS);
	assert!(body.len() < MAX_TARGET_TEXT_CHARS + 60);
	assert!(body.contains("the text was cut at"));
	assert_eq!(cut_chars("short", MAX_TARGET_TEXT_CHARS), "short");
}

#[test]
fn a_targets_paragraph_quotes_a_text_and_names_a_file() {
	let text = Target::Text {
		name: "the plan".to_string(),
		slug: "the-plan".to_string(),
		body: "two lines\nof text".to_string(),
	};
	assert!(text.paragraph().contains("> two lines\n> of text"));
}
