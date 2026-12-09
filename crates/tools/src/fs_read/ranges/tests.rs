use super::*;
use serde_json::json;

#[test]
fn default_read_is_bounded_but_explicit_ranges_remain_unrestricted() {
	let text = (1..=200)
		.map(|line| format!("line {line}"))
		.collect::<Vec<_>>()
		.join("\n");
	let default_out =
		format_read_file_response("large.txt", &text, false, &ReadFileArgs::default())
			.unwrap();
	assert!(default_out.starts_with("file: large.txt (lines 1..80 of 200)"));
	assert!(!default_out.contains("81#"));

	let explicit = format_read_file_response(
		"large.txt",
		&text,
		false,
		&ReadFileArgs {
			end_line: Some(200),
			..Default::default()
		},
	)
	.unwrap();
	assert!(explicit.starts_with("file: large.txt (lines 1..200 of 200)"));
}

#[test]
fn read_headers_carry_full_content_revision_for_ranges_symbols_and_empty() {
	let src = "use std::io;\n\n/// Greet helper\npub fn greet() {\n    println!(\"hi\");\n}\n";
	let rev = format!("rev={}", content_revision(src));
	let range_out = format_read_file_response(
		"lib.rs",
		src,
		false,
		&ReadFileArgs {
			ranges: Some(RangesInput::Text("1-1, -2".into())),
			..Default::default()
		},
	)
	.unwrap();
	assert!(range_out.starts_with(&format!("file: lib.rs (lines 1, 5..6 of 6) {rev}\n")));

	let sym_out = format_read_file_response(
		"lib.rs",
		src,
		false,
		&ReadFileArgs {
			symbol: Some("greet".into()),
			..Default::default()
		},
	)
	.unwrap();
	assert!(sym_out.starts_with("file: lib.rs (lines "));
	assert!(sym_out.contains(&rev));

	// Identical selected lines but different unselected content must yield different revs.
	let changed = src.replace("hi", "bye");
	let span_args = ReadFileArgs {
		ranges: Some(RangesInput::Text("1-2".into())),
		..Default::default()
	};
	let a = format_read_file_response("lib.rs", src, false, &span_args).unwrap();
	let b = format_read_file_response("lib.rs", &changed, false, &span_args).unwrap();
	assert!(a.contains(&format!("rev={}", content_revision(src))));
	assert!(b.contains(&format!("rev={}", content_revision(&changed))));
	assert_ne!(a, b);

	let empty =
		format_read_file_response("empty.txt", "", false, &ReadFileArgs::default()).unwrap();
	assert_eq!(
		empty,
		format!("file: empty.txt (0L, empty) rev={}", content_revision(""))
	);
}

#[test]
fn read_file_supports_single_spans_and_validates_bounds() {
	let text = "alpha\nbeta\ngamma\n";
	let out = format_read_file_response(
		"demo.txt",
		text,
		false,
		&ReadFileArgs {
			start_line: Some(2),
			end_line: Some(3),
			..Default::default()
		},
	)
	.unwrap();
	assert!(out.starts_with(&format!(
		"file: demo.txt (lines 2..3 of 3) rev={}\n",
		content_revision(text)
	)));
	assert!(out.contains(&format!("2#{}|beta\n3#", line_hash("beta"))));

	for bad in [
		ReadFileArgs {
			start_line: Some(0),
			..Default::default()
		},
		ReadFileArgs {
			start_line: Some(4),
			..Default::default()
		},
		ReadFileArgs {
			start_line: Some(3),
			end_line: Some(1),
			..Default::default()
		},
	] {
		assert!(format_read_file_response("demo.txt", text, false, &bad).is_err());
	}
}

#[test]
fn read_file_supports_serde_untagged_ranges_tail_and_multi_symbol_lookup() {
	let src = "use std::io;\n\n/// Greet helper\npub fn greet() {\n    println!(\"hi\");\n}\n\nfn tail_one() {}\nfn tail_two() {}\n";

	let str_args: ReadFileArgs = serde_json::from_value(json!({
		"file": "lib.rs",
		"ranges": "1-1, -2"
	}))
	.unwrap();
	let multi = format_read_file_response("lib.rs", src, false, &str_args).unwrap();
	assert!(multi.contains("lines 1, 8..9 of 9"));
	assert!(multi.contains("\n...\n"));
	assert!(multi.contains("|fn tail_two() {}"));

	let pair_args: ReadFileArgs = serde_json::from_value(json!({
		"file": "lib.rs",
		"ranges": [[1, 1], [-2, -1]]
	}))
	.unwrap();
	let pair_multi = format_read_file_response("lib.rs", src, false, &pair_args).unwrap();
	assert_eq!(multi, pair_multi);

	let tail = format_read_file_response(
		"lib.rs",
		src,
		false,
		&ReadFileArgs {
			tail: Some(2),
			..Default::default()
		},
	)
	.unwrap();
	assert!(tail.contains("lines 8..9 of 9"));

	let multi_sym = format_read_file_response(
		"lib.rs",
		src,
		false,
		&ReadFileArgs {
			symbol: Some("greet, tail_two".to_string()),
			..Default::default()
		},
	)
	.unwrap();
	assert!(multi_sym.contains("lines 3..6, 9 of 9"));
}

#[test]
fn symbol_queries_are_deduped_capped_and_hinted() {
	let names = (0..15).map(|n| format!("f{}", n)).collect::<Vec<_>>();
	let args = ReadFileArgs {
		symbol: Some(names.join(",")),
		..Default::default()
	};
	let (queries, truncated) = collect_symbol_queries(&args);
	assert_eq!(queries.len(), MAX_SYMBOL_QUERIES);
	assert_eq!(queries[0], "f0");
	assert_eq!(queries.last().unwrap(), "f11");
	assert!(truncated);

	let src = (0..=20)
		.map(|n| "fn f".to_owned() + &n.to_string() + "() {}")
		.collect::<Vec<_>>()
		.join("\n");
	let out = format_read_file_response("many.rs", &src, false, &args).unwrap();
	assert!(out.contains("symbol queries truncated at 12"));

	let small = ReadFileArgs {
		symbol: Some("alpha,beta,alpha".to_string()),
		symbols: Some(vec![" beta ".into(), "gamma".into()]),
		..Default::default()
	};
	let (queries, truncated) = collect_symbol_queries(&small);
	assert_eq!(queries, vec!["alpha", "beta", "gamma"]);
	assert!(!truncated);
}
