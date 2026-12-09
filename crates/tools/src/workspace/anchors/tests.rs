use super::*;

#[test]
fn line_hash_and_line_anchor_serde_roundtrip() {
	let h1 = line_hash("fn main() {");
	let h2 = line_hash("fn main() {\r");
	assert_eq!(h1, h2);
	assert_eq!(h1.to_string().len(), 2);

	let anchor_str = format!("\"2#{h1}\"");
	let parsed: LineAnchor = serde_json::from_str(&anchor_str).unwrap();
	assert_eq!(serde_json::to_string(&parsed).unwrap(), anchor_str);

	let bof: LineAnchor = serde_json::from_str("\"bof\"").unwrap();
	assert_eq!(bof, LineAnchor::Bof);
	assert!(serde_json::from_str::<LineAnchor>("\"0#aa\"").is_err());
	assert!(serde_json::from_str::<LineAnchor>("\"2#zz\"").is_err());
}

#[test]
fn line_anchor_reports_hash_mismatch_with_actual_anchor() {
	let lines = vec!["alpha".to_string(), "beta".to_string()];
	let good: LineAnchor = format!("2#{}", line_hash("beta")).parse().unwrap();
	assert_eq!(good.resolve_line(&lines).unwrap(), 2);

	let bad: LineAnchor = "2#ff".parse().unwrap();
	let err = bad.resolve_line(&lines).unwrap_err().to_string();
	assert!(err.contains("hash mismatch at line 2"));
	assert!(err.contains(&good.to_string()));
}

#[test]
fn line_anchor_relocates_unique_drifted_single_and_span_anchors() {
	let lines: Vec<String> = vec![
		"// inserted header 1",
		"// inserted header 2",
		"pub fn compute_value(x: i32) -> i32 {",
		"\tx + 1",
		"}",
	]
	.into_iter()
	.map(str::to_string)
	.collect();

	let drifted_fn: LineAnchor =
		format!("1#{}", line_hash("pub fn compute_value(x: i32) -> i32 {"))
			.parse()
			.unwrap();
	assert_eq!(
		drifted_fn.resolve_line_relocated(&lines).unwrap(),
		(3, Some(1))
	);

	let drifted_end: LineAnchor = format!("3#{}", line_hash("}")).parse().unwrap();
	assert_eq!(
		resolve_span_relocated(drifted_fn, Some(drifted_end), &lines).unwrap(),
		(3, 5, Some((1, 3)))
	);
}

#[test]
fn count_file_lines_matches_split_file_lines_across_edge_cases() {
	let samples = [
		"",
		"\n",
		"\r\n",
		"single",
		"single\n",
		"single\r\n",
		"a\nb",
		"a\nb\n",
		"a\r\nb\r\n",
		"a\n\nc\n",
	];
	for sample in samples {
		assert_eq!(
			count_file_lines(sample),
			split_file_lines(sample).lines.len(),
			"mismatch for {sample:?}"
		);
	}
}
