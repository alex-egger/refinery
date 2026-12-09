use super::*;

#[test]
fn the_engine_and_the_model_have_their_places_under_the_cache() {
	let cache = crate::local::cache_dir().unwrap();
	assert_eq!(
		engine_dir().unwrap(),
		cache.join("image").join("engine").join(PLATFORM)
	);
	assert_eq!(
		model_dir().unwrap(),
		cache.join("image").join("models").join(MODEL)
	);
	// The model is the catalog's drawing model, as it is published: 2.6 GB in three files.
	let draw = models::by(models::Kind::Draw);
	assert_eq!(MODEL, draw.id);
	assert_eq!(draw.files.len(), 3);
	assert_eq!(draw.bytes(), 2_580_060_470);
	assert!(
		draw.files
			.iter()
			.all(|file| file.at.ends_with(".safetensors"))
	);
	if let Some((file, bytes, checksum)) = ENGINE {
		assert_eq!(checksum.len(), 64);
		assert!(bytes > 1_000_000);
		assert!(file.ends_with(".zip"));
	}
	assert!(RELEASE.ends_with("master-906-2a4ebba"));
}

#[test]
fn a_prompt_goes_to_the_engine_as_a_caption() {
	assert_eq!(
		caption("  a red fox in the snow  "),
		"a red fox in the snow"
	);
	assert_eq!(caption("first line\nsecond line"), "first line");
	assert_eq!(caption(""), "");
	let cut = caption(&"word ".repeat(100));
	assert!(cut.chars().count() <= 300, "{}", cut.chars().count());
	assert!(cut.ends_with("word"), "{cut}");
	// One long word is cut where the limit is.
	assert_eq!(caption(&"x".repeat(400)).chars().count(), 300);
}

#[test]
fn a_loader_refusing_the_binary_is_told_apart_from_a_draw_gone_wrong() {
	assert!(wont_start(
		"/lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.43' not found"
	));
	assert!(wont_start(
		"error while loading shared libraries: libzstd.so.1: cannot open shared object file"
	));
	assert!(!wont_start("sampling failed: shape mismatch"));
	assert!(!wont_start(""));
}
