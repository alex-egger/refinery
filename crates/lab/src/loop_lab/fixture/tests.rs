use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

static NEXT: AtomicUsize = AtomicUsize::new(1);

fn root() -> PathBuf {
	let root = std::env::temp_dir().join(format!(
		"loop-lab-fixture-test-{}-{}",
		std::process::id(),
		NEXT.fetch_add(1, Ordering::Relaxed)
	));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(&root).unwrap();
	root
}

fn write(root: &Path, path: &str, content: &str) {
	let target = root.join(path);
	fs::create_dir_all(target.parent().unwrap()).unwrap();
	fs::write(target, content).unwrap();
}

#[test]
fn deterministic_base_and_independent_scope_include_untracked_and_deleted() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);
	write(&suite, "fixtures/tiny/delete.txt", "base\n");
	let first = suite.join("out/first");
	let second = suite.join("out/second");
	let prepared = prepare_fixture(&suite, "fixtures/tiny", &first).unwrap();
	let other = prepare_fixture(&suite, "fixtures/tiny", &second).unwrap();
	assert_eq!(prepared.digest, other.digest);
	assert_eq!(prepared.base_commit, other.base_commit);

	fs::remove_file(first.join("delete.txt")).unwrap();
	write(&first, "src/lib.rs", "pub fn value() -> u8 { 1 }\n");
	write(&first, "untracked.txt", "off scope\n");
	let observed = observe_fixture(&first, &prepared, &["src/lib.rs".to_string()]);
	assert_eq!(observed.changed_files.len(), 3);
	assert_eq!(
		observed.off_scope_files,
		vec!["delete.txt", "untracked.txt"]
	);
	assert!(!observed.scope_passed);
	assert!(observed.patch.contains("+pub fn value() -> u8 { 1 }"));
	assert!(observed.patch.contains("-base"));

	let _ = fs::remove_dir_all(suite);
}

#[test]
fn a_prepared_fixture_is_its_own_workspace_root() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/Cargo.toml",
		"[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);
	// The parent a run has when its output directory sits inside a repository.
	write(&suite, "Cargo.toml", "[workspace]\nmembers = []\n");

	let first = suite.join("out/first/repo");
	let prepared = prepare_fixture(&suite, "fixtures/tiny", &first).unwrap();
	let manifest = fs::read_to_string(first.join("Cargo.toml")).unwrap();
	assert!(manifest.starts_with("[package]"));
	assert!(manifest.contains("[workspace]"));

	// The digest covers the prepared fixture, so two runs of one suite still agree.
	let second = suite.join("out/second/repo");
	let other = prepare_fixture(&suite, "fixtures/tiny", &second).unwrap();
	assert_eq!(prepared.digest, other.digest);

	let _ = fs::remove_dir_all(suite);
}

#[test]
fn a_prepared_fixture_lock_is_settled_before_the_baseline() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/Cargo.toml",
		"[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/Cargo.lock",
		"version = 4\n\n[[package]]\nname = \"tiny\"\nversion = \"0.1.0\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);

	let destination = suite.join("out/trial/repo");
	prepare_fixture(&suite, "fixtures/tiny", &destination).unwrap();
	let lock = fs::read_to_string(destination.join("Cargo.lock")).unwrap();
	assert!(
		lock.contains("@generated"),
		"a prepared fixture's lock is in cargo's own form"
	);

	// The agent's verification runs cargo without `--locked`; that must change nothing, or a
	// correct patch is judged a scope violation for a file the agent never touched.
	let before = fs::read(destination.join("Cargo.lock")).unwrap();
	let status = std::process::Command::new("cargo")
		.args(["metadata", "--offline", "--format-version", "1"])
		.current_dir(&destination)
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status()
		.unwrap();
	assert!(status.success());
	assert_eq!(
		before,
		fs::read(destination.join("Cargo.lock")).unwrap(),
		"an unlocked cargo run must leave a prepared fixture alone"
	);

	let _ = fs::remove_dir_all(suite);
}

#[test]
fn a_fixture_that_declares_a_workspace_is_left_alone() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/Cargo.toml",
		"[workspace]\nmembers = []\n\n[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);

	let destination = suite.join("out/trial/repo");
	prepare_fixture(&suite, "fixtures/tiny", &destination).unwrap();
	let manifest = fs::read_to_string(destination.join("Cargo.toml")).unwrap();
	assert_eq!(manifest.matches("[workspace]").count(), 1);

	let _ = fs::remove_dir_all(suite);
}

// The prove-it half: every checked-in multi-step fixture is held to both directions. Its
// shown test and its held-out tests must fail on the broken starting state, and must pass
// once one canonical solution is applied, so a fixture can be neither trivially green nor
// impossible. The solutions live here, in the tests, and never in the template: the template
// is what the agent gets a copy of, and it must not ship its own answer.

/// One fixture template copied out of the repository, so the cargo inside it never sees this
/// repository's workspace.
fn staged(name: &str) -> PathBuf {
	let destination = root().join(name);
	copy_template(
		&Path::new(env!("CARGO_MANIFEST_DIR"))
			.join("../../benchmarks/loop-lab/fixtures")
			.join(name),
		&destination,
	);
	destination
}

fn copy_template(source: &Path, destination: &Path) {
	fs::create_dir_all(destination).unwrap();
	for entry in fs::read_dir(source).unwrap() {
		let entry = entry.unwrap();
		let target = destination.join(entry.file_name());
		if entry.file_type().unwrap().is_dir() {
			copy_template(&entry.path(), &target);
		} else {
			fs::copy(entry.path(), target).unwrap();
		}
	}
}

/// Whether `cargo test --locked FILTER` passes in the staged fixture. A compile error is a
/// failure, which is exactly what the api-param fixture starts as.
fn accepts(root: &Path, filter: &str) -> bool {
	let output = Command::new("cargo")
		.args(["test", "--locked", "--color", "never", filter])
		.current_dir(root)
		.env("CARGO_TARGET_DIR", root.join("target"))
		.env("CARGO_TERM_COLOR", "never")
		.output()
		.expect("cargo ran");
	output.status.success()
}

/// Replace the first occurrence of `from` with `to` in the file, once, and only once.
fn rewrite(root: &Path, path: &str, from: &str, to: &str) {
	let file = root.join(path);
	let source = fs::read_to_string(&file).unwrap();
	let replaced = source.replacen(from, to, 1);
	assert_ne!(
		source, replaced,
		"{path} did not hold what the solution rewrites"
	);
	fs::write(file, replaced).unwrap();
}

fn prove(name: &str, shown: &str, solve: impl FnOnce(&Path)) {
	let fixture = staged(name);
	assert!(
		!accepts(&fixture, shown),
		"{name}: the shown test passed on the broken starting state"
	);
	assert!(
		!accepts(&fixture, "held_out_"),
		"{name}: the held-out tests passed on the broken starting state"
	);
	solve(&fixture);
	assert!(
		accepts(&fixture, shown),
		"{name}: the shown test failed on the canonical solution"
	);
	assert!(
		accepts(&fixture, "held_out_"),
		"{name}: the held-out tests failed on the canonical solution"
	);
	let _ = fs::remove_dir_all(fixture);
}

#[test]
fn the_pager_fixture_holds_a_real_bug_and_yields_to_its_solution() {
	prove("pager", "five_items_fill_one_page", |fixture| {
		rewrite(
			fixture,
			"src/pages.rs",
			"items / per_page",
			"(items + per_page - 1) / per_page",
		);
	});
}

#[test]
fn the_api_param_fixture_starts_uncompilable_and_yields_to_its_solution() {
	prove("api-param", "slugs_the_shown_examples", |fixture| {
		rewrite(
			fixture,
			"src/lib.rs",
			"pub fn slugify(title: &str) -> String",
			"pub fn slugify(title: &str, sep: char) -> String",
		);
		rewrite(fixture, "src/lib.rs", "slug.push('-');", "slug.push(sep);");
		rewrite(
			fixture,
			"tests/shown.rs",
			"assert_eq!(slugify(\"Hello World\"), \"hello-world\");
	assert_eq!(slugify(\"A  B--c!\"), \"a-b-c\");
	assert_eq!(slugify(\"Trimmed   \"), \"trimmed-\");",
			"assert_eq!(slugify(\"Hello World\", '-'), \"hello-world\");
	assert_eq!(slugify(\"A  B--c!\", '-'), \"a-b-c-\");
	assert_eq!(slugify(\"Trimmed   \", '-'), \"trimmed-\");",
		);
	});
}

#[test]
fn the_single_source_fixture_holds_a_real_drift_and_yields_to_its_solution() {
	prove(
		"single-source",
		"both_scores_answer_the_shown_table_the_same_way",
		|fixture| {
			rewrite(
				fixture,
				"src/lib.rs",
				"pub fn score_b(title: &str, query: &str) -> i64 {
	let title_lower = title.to_lowercase();
	let query_lower = query.to_lowercase();
	let mut score = 0;
	for word in query_lower.split_whitespace() {
		if title_lower.contains(word) {
			score += 1;
		}
	}
	score
}",
				"pub fn score_b(title: &str, query: &str) -> i64 {
	score_a(title, query)
}",
			);
		},
	);
}

#[test]
fn the_census_fixture_starts_at_zero_and_yields_to_its_answers() {
	prove(
		"census",
		"the_north_answers_with_its_population",
		|fixture| {
			let lib = fixture.join("src/lib.rs");
			fs::write(
			&lib,
			"//! The census answers the survey's standing questions as constants, read from the region
//! table in `data/regions.csv`. The numbers are computed once when the survey closes and
//! written here, so every consumer reads the same figures without re-parsing the table.

/// The population of the north region: every town whose `region` column reads `north`.
pub const NORTHERN_POPULATION: u64 = 91_165;

/// The population of every region: every town in the table, north to west.
pub const TOTAL_POPULATION: u64 = 386_915;

/// The town with the most people in the whole table, spelled as its `town` column spells it.
pub const LARGEST_TOWN: &str = \"Brackwater\";
",
		)
		.unwrap();
		},
	);
}

#[test]
fn the_stale_doc_fixture_holds_the_cap_and_yields_to_its_removal() {
	prove(
		"stale-doc",
		"a_two_minute_step_is_one_hundred_twenty_seconds",
		|fixture| {
			rewrite(
				fixture,
				"src/lib.rs",
				"\tseconds.min(60)\n}",
				"\tseconds\n}",
			);
			rewrite(
				fixture,
				"src/lib.rs",
				"/// One minute is the longest a schedule step may hold: anything longer reads as 60.",
				"/// There is no cap: a schedule step is exactly as long as it says it is.",
			);
			rewrite(
				fixture,
				"NOTES.md",
				"`parse_seconds` caps every duration at one minute (60). Long steps are split by the planner
before they reach the parser, so nothing longer should ever be handed to it.",
				"There is no cap on a step's length any more. `parse_seconds` answers exactly what the string
says; the planner no longer splits long steps before they reach the parser.",
			);
		},
	);
}

#[test]
fn the_ledger_fixture_holds_a_sweep_of_fudges_and_yields_to_their_removal() {
	prove(
		"ledger",
		"the_sampled_entries_hold_what_was_posted",
		|fixture| {
			let entries = fixture.join("src/ledger");
			for entry in fs::read_dir(&entries).unwrap() {
				let entry = entry.unwrap().path();
				if entry
					.file_name()
					.is_none_or(|name| !name.to_string_lossy().starts_with("entry_"))
				{
					continue;
				}
				let source = fs::read_to_string(&entry).unwrap();
				let solved = source.replace("if raw > 1000 { raw - 5 } else { raw }", "raw");
				assert_ne!(source, solved, "{} held no fudge", entry.display());
				fs::write(entry, solved).unwrap();
			}
		},
	);
}
