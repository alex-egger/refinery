use super::*;

#[test]
fn json_serialized_len_matches_to_string_byte_for_byte() {
	let cases: &[(&str, serde_json::Value)] = &[
		(
			"nested objects",
			serde_json::json!({"outer": {"inner": {"flag": true}}, "empty": {}, "none": null}),
		),
		(
			"nested arrays",
			serde_json::json!([1, [2, [3, 4]], {"items": [false, true, null]}]),
		),
		(
			"escaped UTF-8 string",
			serde_json::json!("quote: \" backslash: \\ newline: \n tab: \t café 日本語 😀"),
		),
		(
			"numbers",
			serde_json::json!([0, -42, 123.4567, 1e30, 1e-7, -0.0, u64::MAX, i64::MIN]),
		),
		(
			"booleans and null",
			serde_json::json!({"t": true, "f": false, "n": null}),
		),
		("bare scalars", serde_json::Value::Bool(true)),
		("bare null", serde_json::Value::Null),
	];

	for (label, value) in cases {
		let serialized = serde_json::to_string(value).unwrap();
		assert_eq!(
			json_serialized_len(value),
			serialized.len(),
			"length mismatch for {label}: {serialized}"
		);
	}

	// A large nested value forces many small writes through the counting sink.
	let big = serde_json::Value::Array(
		(0..512)
			.map(|i| {
				serde_json::json!({
					"i": i,
					"text": "café 😀\n\"",
					"ok": true,
					"nothing": null
				})
			})
			.collect(),
	);
	assert_eq!(
		json_serialized_len(&big),
		serde_json::to_string(&big).unwrap().len()
	);
}
