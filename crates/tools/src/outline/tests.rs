use super::*;

#[test]
fn code_outline_tracks_imports_attrs_and_ignores_braces_in_strings() {
	let src = [
		"use std::fs;",
		"use std::{",
		"    io, path::Path,",
		"};",
		"",
		"/// Documentation for Config",
		"#[derive(Debug, Clone)]",
		"pub struct Config<'a> {",
		"    pub label: &'a str,",
		"}",
		"",
		"impl<'a> Config<'a> {",
		"    pub fn brace_tricky(&self) -> &'static str {",
		"        let _ch = '{';",
		"        let _raw = r#\" } not a closing brace { \"#;",
		"        \"also } ignored\"",
		"    }",
		"}",
	];
	let outline = extract_code_outline(&src, 2);
	assert_eq!(outline.len(), 4);
	assert!(outline[0].starts_with("1#") && outline[0].contains("..4#"));
	assert!(outline[0].contains("use ... (2 imports)"));

	assert!(outline[1].starts_with("8#") && outline[1].contains("..10#"));
	assert!(outline[1].contains("[#[attr] 7#"));

	let struct_spans = find_symbol_spans(&src, false, "Config").unwrap();
	assert_eq!(struct_spans[0], (6, 10));

	let method_spans = find_symbol_spans(&src, false, "Config::brace_tricky").unwrap();
	assert_eq!(method_spans, vec![(13, 17)]);
}

#[test]
fn markdown_outline_skips_fences_and_resolves_section_spans() {
	let md = [
		"# Heading One",
		"intro text",
		"```bash",
		"# not a heading",
		"```",
		"## Sub Section",
		"details",
		"# Heading Two",
		"end",
	];
	let outline = extract_markdown_outline(&md, 2);
	assert_eq!(outline.len(), 3);

	let sub_span = find_symbol_spans(&md, true, "Sub Section").unwrap();
	assert_eq!(sub_span, vec![(6, 7)]);
}

#[test]
fn multi_outline_batch_is_capped_at_twelve_with_truncation_hint() {
	let dir = crate::workspace::WORKSPACE_ROOT.join("target/test_outline_cap");
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(&dir).unwrap();
	for n in 0..15 {
		fs::write(
			dir.join(format!("f{n:02}.rs")),
			format!("pub fn f{}() {{}}\n", n),
		)
		.unwrap();
	}

	let out = file_outline_exec(FileOutlineArgs {
		file: Some("target/test_outline_cap".to_string()),
		..Default::default()
	})
	.unwrap();
	assert!(out.contains("code_map: 12 file(s)"));
	assert!(out.contains("[truncated at 12 files]"));
	assert!(out.contains("f00.rs"));
	assert!(out.contains("f11.rs"));
	assert!(!out.contains("f14.rs"));
	let _ = fs::remove_dir_all(&dir);
}
