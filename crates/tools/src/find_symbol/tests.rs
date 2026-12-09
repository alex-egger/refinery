use super::*;

#[test]
fn find_symbol_locates_existing_types_with_anchors() {
	let res = find_symbol_exec(FindSymbolArgs {
		query: "FindSymbol".to_string(),
		exact: Some(true),
		..Default::default()
	})
	.unwrap();

	assert!(res.contains("FindSymbol"));
	assert!(res.contains("crates/tools/src/find_symbol.rs:"));
	assert!(res.contains("#"));
}

#[test]
fn detect_item_kind_classifies_rust_declarations() {
	assert_eq!(detect_item_kind("pub struct Foo"), "struct");
	assert_eq!(detect_item_kind("pub enum Bar"), "enum");
	assert_eq!(detect_item_kind("pub async fn baz()"), "fn");
	assert_eq!(detect_item_kind("pub trait Quux"), "trait");
	assert_eq!(detect_item_kind("impl Foo"), "impl");
}
#[test]
fn contains_case_insensitive_covers_ascii_unicode_and_boundaries() {
	let lower = "config";
	assert!(contains_case_insensitive(
		"struct Config {",
		"CONFIG",
		lower
	));
	assert!(contains_case_insensitive("Config", "con", "con"));
	assert!(!contains_case_insensitive("Cfg", "CONFIG", lower));
	assert!(contains_case_insensitive("whatever", "", ""));
	assert!(!contains_case_insensitive("a", "abc", "abc"));
	assert!(contains_case_insensitive("café Config", "CONFIG", lower));

	let unicode = "Über";
	let unicode_lower = unicode.to_lowercase();
	assert!(contains_case_insensitive(
		"wert Über alles",
		unicode,
		&unicode_lower
	));
	assert!(!contains_case_insensitive(
		"wert uber alles",
		unicode,
		&unicode_lower
	));
}

#[test]
fn relevance_tier_ranks_exact_names_above_other_matches() {
	let q = "Config";
	let lower = "config";
	assert_eq!(
		relevance_tier("Config", "struct Config", q, lower, q, lower),
		Some(0)
	);
	assert_eq!(
		relevance_tier("config", "struct config", q, lower, q, lower),
		Some(1)
	);
	assert_eq!(
		relevance_tier("ConfigHelper", "struct ConfigHelper", q, lower, q, lower),
		Some(2)
	);
	assert_eq!(
		relevance_tier(
			"MyConfigHelper",
			"struct MyConfigHelper",
			q,
			lower,
			q,
			lower
		),
		Some(3)
	);
	assert_eq!(
		relevance_tier("Foo", "struct Foo where T: Config", q, lower, q, lower),
		Some(4)
	);
	assert_eq!(
		relevance_tier("Foo", "struct Foo", q, lower, q, lower),
		None
	);
	// A `::leaf` query is ranked just like the bare leaf name.
	assert_eq!(
		relevance_tier(
			"Config",
			"struct Config",
			"tool::Config",
			"tool::config",
			q,
			lower
		),
		Some(0)
	);
}

fn candidate(tier: u8, rel_file: &str, line: usize) -> RankedMatch {
	RankedMatch {
		tier,
		symbol: SymbolMatch {
			rel_file: rel_file.to_string(),
			line,
			hash: "ab".to_string(),
			kind: "struct".to_string(),
			name: "Sample".to_string(),
			signature: "pub struct Sample".to_string(),
		},
	}
}

#[test]
fn rank_matches_prefers_exact_match_in_later_alphabetical_file() {
	let ranked = rank_matches(
		vec![
			candidate(3, "src/a.rs", 5), // substring hit in an earlier file
			candidate(4, "src/b.rs", 1),
			candidate(0, "src/z.rs", 42), // exact hit in a later file
		],
		1,
	);
	assert_eq!(ranked.len(), 1);
	assert_eq!(ranked[0].tier, 0);
	assert_eq!(ranked[0].symbol.rel_file, "src/z.rs");
}

#[test]
fn rank_matches_uses_file_and_line_as_stable_tie_breakers() {
	let ranked = rank_matches(
		vec![
			candidate(1, "src/b.rs", 2),
			candidate(1, "src/a.rs", 9),
			candidate(1, "src/a.rs", 3),
			candidate(0, "src/z.rs", 1),
		],
		4,
	);
	let order: Vec<_> = ranked
		.iter()
		.map(|r| (r.symbol.rel_file.as_str(), r.symbol.line))
		.collect();
	assert_eq!(
		order,
		vec![
			("src/z.rs", 1),
			("src/a.rs", 3),
			("src/a.rs", 9),
			("src/b.rs", 2),
		]
	);
}
