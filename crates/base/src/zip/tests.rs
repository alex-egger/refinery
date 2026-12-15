use super::*;

use std::io::Cursor;

#[test]
fn an_entry_is_read_whole_within_a_cap() {
	let bytes = pack(&[("word/document.xml", b"<document/>", false)]);
	let mut cursor = Cursor::new(&bytes);
	let entry = directory(&mut cursor).unwrap().remove(0);
	assert_eq!(read(&mut cursor, &entry, 1_000).unwrap(), b"<document/>");
	assert!(
		read(&mut cursor, &entry, 3)
			.unwrap_err()
			.to_string()
			.contains("is 11 bytes; the most read at once is 3")
	);
}

#[test]
fn the_files_of_an_archive_come_out_whole() {
	let text: &[u8] = b"made in a moment, for a test";
	let long: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
	let bytes = pack(&[("sd-cli", &long, true), ("notes/readme.txt", text, false)]);
	let mut cursor = Cursor::new(&bytes);
	let entries = directory(&mut cursor).unwrap();
	assert_eq!(
		entries
			.iter()
			.map(|entry| (&*entry.name, entry.executable))
			.collect::<Vec<_>>(),
		[("sd-cli", true), ("notes/readme.txt", false)]
	);

	let dir = std::env::temp_dir().join(format!(
		"refinery-zip-{}-{}",
		std::process::id(),
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map(|since| since.as_nanos())
			.unwrap_or_default()
	));
	let _ = std::fs::remove_dir_all(&dir);
	for entry in &entries {
		unpack(&mut cursor, entry, &dir.join(&entry.name)).unwrap();
	}
	assert_eq!(std::fs::read(dir.join("sd-cli")).unwrap(), long);
	assert_eq!(std::fs::read(dir.join("notes/readme.txt")).unwrap(), text);
	let _ = std::fs::remove_dir_all(&dir);

	// A file that is not whole where the archive says is not kept.
	let torn = Entry {
		data_at: entries[0].data_at + 4096,
		..entries[0].clone()
	};
	assert!(unpack(&mut cursor, &torn, &dir.join("sd-cli")).is_err());
	assert!(!dir.join("sd-cli").exists());
}

#[test]
fn what_is_not_a_zip_file_or_not_a_plain_path_is_refused() {
	assert!(directory(&mut Cursor::new(b"PK\x03\x04 not an archive, with no end")).is_err());
	assert_eq!(safe_path("sd-cli"), Some(PathBuf::from("sd-cli")));
	assert_eq!(
		safe_path("a/b/c.so"),
		Some(PathBuf::from("a/b/c/d.so".replace("c/d", "c")))
	);
	for name in [
		"",
		"/etc/passwd",
		"../x",
		"a/../b",
		"a//b",
		"C:\\x",
		"a\\b",
		"a/./b",
	] {
		assert_eq!(safe_path(name), None, "{name:?}");
	}
}
