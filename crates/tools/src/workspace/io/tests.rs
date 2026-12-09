use super::*;

#[test]
fn read_bounded_utf8_sniffs_binary_prefix_and_reads_large_utf8() {
	let tmp = env::temp_dir().join(format!(
		"loop_read_bounded_test_{}_{}",
		std::process::id(),
		ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
	));
	fs::create_dir_all(&tmp).unwrap();

	// 1. Multi-chunk UTF-8 text (> BINARY_SNIFF_BYTES) with multi-byte char straddling 8192 boundary
	let text_path = tmp.join("large_utf8.txt");
	let mut expected = "a".repeat(BINARY_SNIFF_BYTES - 1);
	expected.push('🦀'); // 4-byte UTF-8 sequence crossing byte 8191..8195
	expected.push_str(&"line\n".repeat(1000));
	fs::write(&text_path, expected.as_bytes()).unwrap();
	let got = read_bounded_utf8(&text_path, 1024 * 1024).unwrap();
	assert_eq!(got, expected);

	// 2. Binary file > BINARY_SNIFF_BYTES with NUL in first 8 KiB rejected immediately
	let bin_path = tmp.join("asset.bin");
	let mut bin_data = vec![b'x'; BINARY_SNIFF_BYTES * 4];
	bin_data[128] = 0;
	fs::write(&bin_path, &bin_data).unwrap();
	let err = read_bounded_utf8(&bin_path, 1024 * 1024).unwrap_err();
	assert!(err.to_string().contains("binary file"));

	// 3. Size cap enforced
	let cap_err = read_bounded_utf8(&text_path, 1024).unwrap_err();
	assert!(cap_err.to_string().contains("safety limit"));

	let _ = fs::remove_dir_all(&tmp);
}
