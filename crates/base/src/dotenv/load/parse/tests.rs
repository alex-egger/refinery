//! Tests for reading an env file in the structured formats: what is a variable in each, what is
//! passed over, and which reader a file's name asks for.

// Only the tests that write a tree of env files touch the disk.
#[cfg(unix)]
use std::fs;

use super::*;

fn parsed(text: &str) -> HashMap<String, String> {
	parse_toml_vars(text).unwrap_or_else(|error| panic!("{error}: {text}"))
}

#[test]
fn a_toml_env_file_reads_strings_at_the_top_level_and_under_env() {
	let vars = parsed(concat!(
		"OPENAI_API_KEY = \"top\"\n",
		"REFINERY_MODEL = \"kimi\"\n",
		"PORT = 8080\n",
		"DEBUG = true\n",
		"COUNT = 1_000\n",
		"DATE = 1979-05-27\n",
		"NESTED = { a = \"b\" }\n",
		"LIST = [\"a\"]\n",
		"\"my key\" = \"x\"\n",
		"\"a.b\" = \"x\"\n",
		"[tool]\n",
		"name = \"not-a-variable-place\"\n",
		"[env]\n",
		"GROQ_API_KEY = \"under\"\n",
		"OPENAI_API_KEY = \"over\"\n",
		"PORT = \"eighty\"\n",
		"[environment]\n",
		"ZAI_API_KEY = \"under-too\"\n",
		"OPENAI_API_KEY = \"under-env-wins\"\n",
	));
	// Strings only: a number, a boolean, a date, a table or a list is not a variable, whatever
	// it is called or where it stands.
	assert_eq!(vars.len(), 5, "{vars:?}");
	assert_eq!(vars["OPENAI_API_KEY"], "over");
	assert_eq!(vars["REFINERY_MODEL"], "kimi");
	assert_eq!(vars["GROQ_API_KEY"], "under");
	assert_eq!(vars["PORT"], "eighty");
	assert_eq!(vars["ZAI_API_KEY"], "under-too");
	// A name that is not a variable's is somebody's setting, quoted or not.
	assert!(!vars.contains_key("my key") && !vars.contains_key("a.b"));
	assert!(!vars.contains_key("name"));
}

#[test]
fn a_json_env_file_reads_the_strings_of_the_object_and_under_env() {
	let text = r#"{
		"OPENAI_API_KEY": "top",
		"PORT": 8080,
		"DEBUG": false,
		"LIST": ["a"],
		"NESTED": {"a": "b"},
		"my key": "x",
		"NULLY": null,
		"tool": {"name": "x"},
		"env": {"GROQ_API_KEY": "under", "OPENAI_API_KEY": "over", "PORT": "eighty"},
		"environment": {"ZAI_API_KEY": "under-too", "OPENAI_API_KEY": "under-env-wins"}
	}"#;
	let vars = parse_json_vars(text).unwrap();
	assert_eq!(vars.len(), 4, "{vars:?}");
	assert_eq!(vars["OPENAI_API_KEY"], "over");
	assert_eq!(vars["GROQ_API_KEY"], "under");
	assert_eq!(vars["PORT"], "eighty");
	assert_eq!(vars["ZAI_API_KEY"], "under-too");
	assert!(!vars.contains_key("my key"));
}

#[test]
fn a_structured_file_of_another_shape_is_refused_with_what_is_wrong_with_it() {
	// TOML that stops being TOML, saying what and where.
	let said = parse_toml_vars("A = \"unterminated\n").unwrap_err();
	assert!(
		said.contains("TOML parse error at line 1, column 18"),
		"{said}"
	);
	assert!(
		said.ends_with("invalid basic string, expected `\"`\n"),
		"{said}"
	);
	// The same name twice, which TOML refuses.
	let said = parse_toml_vars("A = \"one\"\nA = \"two\"\n").unwrap_err();
	assert!(
		said.contains("at line 2, column 1") && said.ends_with("duplicate key\n"),
		"{said}"
	);

	// JSON that stops being JSON, and JSON that is not an object at all.
	assert_eq!(
		parse_json_vars("{\"A\": \"unterminated}").unwrap_err(),
		"EOF while parsing a string at line 1 column 20"
	);
	assert_eq!(
		parse_json_vars("{not json}").unwrap_err(),
		"key must be a string at line 1 column 2"
	);
	for (text, says) in [
		("[\"OPENAI_API_KEY\"]", "not an object of names to values"),
		("\"just text\"", "not an object of names to values"),
		("null", "not an object of names to values"),
	] {
		let said = parse_json_vars(text).unwrap_err();
		assert!(said.contains(says), "{text}: {said}");
	}
	// An object of nothing but numbers is an env file with nothing in it.
	assert!(parse_json_vars("{\"PORT\": 8080}").unwrap().is_empty());
	assert!(parse_toml_vars("").unwrap().is_empty());
	assert!(parse_json_vars("{}").unwrap().is_empty());
}

#[test]
fn only_a_variable_s_name_is_one() {
	for good in ["A", "a_b", "A1", "_", "OPENAI_API_KEY", "1OK"] {
		assert!(is_variable_name(good), "{good}");
	}
	for bad in [
		"", " ", "my key", "a.b", "a-b", "a/b", "A=B", "é", "A\n", "A:",
	] {
		assert!(!is_variable_name(bad), "{bad:?}");
	}
}

/// A directory holding one env file of each name, each saying the same thing its own way.
#[cfg(unix)]
struct OneOfEach {
	dir: PathBuf,
}

#[cfg(unix)]
impl OneOfEach {
	fn new() -> Self {
		let dir = std::env::temp_dir().join(format!(
			"refinery-env-read-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		fs::create_dir_all(&dir).unwrap();
		for (name, body) in OneOfEach::bodies() {
			fs::write(dir.join(name), body).unwrap();
		}
		Self { dir }
	}

	fn bodies() -> Vec<(&'static str, &'static str)> {
		vec![
			(".env", "# a comment\nexport A=one\r\n"),
			(".env.local", "A=one\n"),
			// Read as dotenv lines, this file would come to the top level's value.
			("env.toml", "A = \"top\"\n[env]\nA = \"one\"\n"),
			(".env.yaml", "A: one\n"),
			(".env.yml", "A: 'one'\n"),
			("env.yaml", "A: \"one\"\n"),
			("env.yml", "A: one # a comment\n"),
			(".env.json", "{\"A\": \"one\"}\n"),
			("env.json", "{\"A\": \"one\"}\n"),
		]
	}
}

#[cfg(unix)]
impl Drop for OneOfEach {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.dir);
	}
}

#[cfg(unix)]
#[test]
fn a_file_is_read_in_the_format_its_name_asks_for() {
	let tree = OneOfEach::new();
	for (name, _) in OneOfEach::bodies() {
		let vars =
			read_vars(&tree.dir.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
		assert_eq!(vars["A"], "one", "{name}");
		assert_eq!(vars.len(), 1, "{name}: {vars:?}");
	}
	// With Notepad's mark at the top and Windows' line endings, each reads the same.
	for (name, body) in OneOfEach::bodies() {
		fs::write(tree.dir.join(name), format!("\u{feff}{body}")).unwrap();
		let vars =
			read_vars(&tree.dir.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
		assert_eq!(vars["A"], "one", "{name}");
	}
}

#[cfg(unix)]
#[test]
fn a_file_that_is_wrong_in_its_format_or_missing_is_an_error_naming_it() {
	let tree = OneOfEach::new();
	fs::write(tree.dir.join("env.toml"), "A = \"unterminated\n").unwrap();
	let said = read_vars(&tree.dir.join("env.toml"))
		.unwrap_err()
		.to_string();
	assert!(said.contains("invalid env file at '"), "{said}");
	assert!(said.contains("env.toml"), "{said}");
	fs::write(tree.dir.join(".env.yaml"), "A: [unclosed\n").unwrap();
	let said = read_vars(&tree.dir.join(".env.yaml"))
		.unwrap_err()
		.to_string();
	assert!(said.contains("invalid env file at '"), "{said}");
	assert!(said.contains(".env.yaml"), "{said}");
	assert!(said.contains("line "), "{said}");

	let said = read_vars(&tree.dir.join(".env.not-there"))
		.unwrap_err()
		.to_string();
	assert!(said.contains("failed to read '"), "{said}");
	assert!(said.contains(".env.not-there"), "{said}");
}
