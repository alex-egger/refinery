//! Tests for saving a key: what the file keeps, what it gains, and what is refused.

use super::*;

use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

/// Isolated fixture directory removed on drop, even if an assertion fails.
struct ScopedTempDir(PathBuf);

impl ScopedTempDir {
	fn new(tag: &str) -> Self {
		let path = std::env::temp_dir().join(format!(
			"refinery-key-{tag}-{}-{}",
			std::process::id(),
			TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(&path).unwrap();
		Self(path)
	}

	fn file(&self) -> PathBuf {
		self.0.join("config.toml")
	}
}

impl Drop for ScopedTempDir {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.0);
	}
}

/// What the file at `path` says, as a table.
fn read(path: &Path) -> toml::Table {
	toml::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn text(path: &Path) -> String {
	fs::read_to_string(path).unwrap()
}

#[test]
fn a_key_goes_into_a_file_that_has_none_and_reads_back() {
	let root = ScopedTempDir::new("fresh");
	let saved = save_in(&root.file(), "sk-abc123", None, None).unwrap();
	assert_eq!(saved.provider, "openai");
	assert!(!saved.dropped_local);
	assert_eq!(read(&root.file())["personal"].as_str(), Some("sk-abc123"));
	// A key that starts the way Anthropic's do is read as Anthropic's.
	let saved = save_in(&root.file(), "sk-ant-abc123", None, None).unwrap();
	assert_eq!(saved.provider, "anthropic");
}

#[test]
fn the_key_is_written_where_the_file_can_be_read_by_its_owner_alone() {
	let root = ScopedTempDir::new("mode");
	save_in(&root.file(), "sk-abc123", None, None).unwrap();
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		let mode = fs::metadata(root.file()).unwrap().permissions().mode();
		assert_eq!(
			mode & 0o777,
			0o600,
			"the key file is readable by its owner alone"
		);
	}
}

#[test]
fn comments_and_every_other_setting_survive() {
	let root = ScopedTempDir::new("keeps");
	fs::write(
		root.file(),
		"# mine\npersonal = \"old\"\nmodel = \"kimi\"\n\n[budget]\nmax_turns = 12\n",
	)
	.unwrap();
	save_in(&root.file(), "sk-new", None, None).unwrap();
	let after = text(&root.file());
	assert!(after.contains("# mine"), "the comment is gone: {after}");
	let table = read(&root.file());
	assert_eq!(table["personal"].as_str(), Some("sk-new"));
	assert_eq!(table["model"].as_str(), Some("kimi"));
	assert_eq!(table["budget"]["max_turns"].as_integer(), Some(12));
	// One key, not two.
	assert_eq!(after.matches("personal").count(), 1, "{after}");
}

#[test]
fn a_file_that_spells_the_key_another_way_keeps_its_spelling() {
	let root = ScopedTempDir::new("alias");
	fs::write(root.file(), "api_key = \"old\"\n").unwrap();
	save_in(&root.file(), "sk-new", None, None).unwrap();
	let after = text(&root.file());
	assert!(after.contains("api_key"), "{after}");
	assert!(!after.contains("personal"), "{after}");
	assert_eq!(read(&root.file())["api_key"].as_str(), Some("sk-new"));
}

#[test]
fn a_key_is_added_above_the_first_table_and_never_inside_one() {
	let root = ScopedTempDir::new("table");
	fs::write(root.file(), "[keys]\nbrave = \"b\"\n").unwrap();
	save_in(&root.file(), "sk-new", None, None).unwrap();
	let table = read(&root.file());
	assert_eq!(table["personal"].as_str(), Some("sk-new"));
	// The lookup key beside it is still the table's own.
	assert_eq!(table["keys"]["brave"].as_str(), Some("b"));
}

#[test]
fn a_provider_local_line_goes_so_the_key_is_used() {
	let root = ScopedTempDir::new("local");
	fs::write(root.file(), "provider = \"local\"\nmodel = \"kimi\"\n").unwrap();
	let saved = save_in(&root.file(), "sk-new", None, None).unwrap();
	assert!(saved.dropped_local);
	let table = read(&root.file());
	assert!(table.get("provider").is_none());
	assert_eq!(table["personal"].as_str(), Some("sk-new"));
}

#[test]
fn an_address_and_a_provider_are_written_beside_the_key() {
	let root = ScopedTempDir::new("beside");
	let saved = save_in(
		&root.file(),
		"sk-new",
		Some("https://openrouter.ai/api/v1"),
		Some("compatible"),
	)
	.unwrap();
	assert_eq!(saved.provider, "compatible");
	let table = read(&root.file());
	assert_eq!(
		table["or_url"].as_str(),
		Some("https://openrouter.ai/api/v1")
	);
	assert_eq!(table["provider"].as_str(), Some("compatible"));

	// An endpoint with no address is not a thing that can be talked to.
	assert!(save_in(&root.file(), "sk-new", None, Some("compatible")).is_err());
}

#[test]
fn what_is_not_a_key_or_an_address_is_refused_and_nothing_is_written() {
	let root = ScopedTempDir::new("refused");
	for bad in ["", "   ", "sk-with\nnewline"] {
		assert!(save_in(&root.file(), bad, None, None).is_err(), "{bad:?}");
	}
	assert!(
		save_in(&root.file(), "sk-ok", Some("openrouter.ai"), None).is_err(),
		"an address without its scheme is refused"
	);
	assert!(
		save_in(&root.file(), "sk-ok", None, Some("local")).is_err(),
		"the model on this machine takes no key"
	);
	assert!(save_in(&root.file(), "sk-ok", None, Some("nonsense")).is_err());
	assert!(!root.file().exists(), "nothing was written for any of them");
}

#[test]
fn a_file_that_is_not_valid_toml_is_left_exactly_as_it_was() {
	let root = ScopedTempDir::new("broken");
	let before = "personal = \n[unclosed\n";
	fs::write(root.file(), before).unwrap();
	let error = save_in(&root.file(), "sk-new", None, None).unwrap_err();
	assert!(error.to_string().contains("not valid TOML"), "{error}");
	assert_eq!(text(&root.file()), before);
}

#[test]
fn what_comes_back_never_holds_the_key() {
	let root = ScopedTempDir::new("quiet");
	let saved = save_in(&root.file(), "sk-secret-value", None, None).unwrap();
	let shown = format!("{saved:?}");
	assert!(!shown.contains("sk-secret-value"), "{shown}");
}

#[test]
fn a_key_that_is_quoted_or_escaped_in_the_file_still_reads_back() {
	let root = ScopedTempDir::new("escapes");
	let key = "sk-with\"quote\\and-backslash";
	save_in(&root.file(), key, None, None).unwrap();
	assert_eq!(read(&root.file())["personal"].as_str(), Some(key));
}
