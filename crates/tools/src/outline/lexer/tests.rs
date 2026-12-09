use super::*;

#[test]
fn rust_code_ranges_skip_comments_and_strings_while_preserving_lifetimes() {
	let code = "// target_id in comment\nlet s = \"target_id\";\nfn use_it<'target_id>(target_id: usize) -> usize { target_id }\n";
	let ranges = rust_code_byte_ranges(code);
	let mut hits = Vec::new();
	for (lo, hi) in ranges {
		for off in find_ident_offsets(&code[lo..hi], "target_id") {
			hits.push(lo + off);
		}
	}
	assert_eq!(hits.len(), 3);
}
