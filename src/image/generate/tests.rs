use super::*;

#[test]
fn a_prompt_becomes_a_file_name() {
	assert_eq!(
		default_path("a red fox in the snow"),
		"images/a-red-fox-in-the-snow.png"
	);
	assert_eq!(
		default_path("  A Teapot, enamel!  "),
		"images/a-teapot-enamel.png"
	);
	assert_eq!(
		default_path("one two three four five six seven eight"),
		"images/one-two-three-four-five-six.png",
		"six words at most"
	);
	// Forty letters at most, cut at the end of a word.
	assert_eq!(
		default_path("abcdefghi jklmnopqr stuvwxyz1 abcdefghi jklmnopqr"),
		"images/abcdefghi-jklmnopqr-stuvwxyz1-abcdefghi.png"
	);
	assert_eq!(
		default_path("supercalifragilisticexpialidocious and then some more words"),
		"images/supercalifragilisticexpialidocious-and.png"
	);
	assert_eq!(default_path("!!! ???"), "images/image.png");
	assert_eq!(
		default_path("teapot — enamel, 2 of 5!"),
		"images/teapot-enamel-2-of-5.png"
	);
}

#[test]
fn a_file_already_there_is_left_alone() {
	let dir = std::env::temp_dir().join(format!(
		"refinery-image-gen-{}-{}",
		std::process::id(),
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map(|since| since.as_nanos())
			.unwrap_or_default()
	));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(dir.join("images")).unwrap();
	let fox = dir.join("images").join("fox.png");
	assert_eq!(free_name(fox.clone()).unwrap(), fox);
	std::fs::write(&fox, b"an earlier fox").unwrap();
	let second = free_name(fox.clone()).unwrap();
	assert_eq!(second, dir.join("images").join("fox-2.png"));
	std::fs::write(&second, b"a second fox").unwrap();
	assert_eq!(
		free_name(fox.clone()).unwrap(),
		dir.join("images").join("fox-3.png")
	);
	assert_eq!(std::fs::read(&fox).unwrap(), b"an earlier fox");

	write(&second, b"the new one").unwrap();
	assert_eq!(
		std::fs::read(&second).unwrap(),
		b"the new one",
		"over the file it chose"
	);
	// A directory that is not there yet is made.
	let nested = dir.join("docs").join("ideas").join("teapot.png");
	write(&nested, b"png").unwrap();
	assert_eq!(std::fs::read(&nested).unwrap(), b"png");
	assert!(!nested.with_extension("png.part-123").exists());
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_report_is_a_record_of_the_file_the_shape_and_the_price() {
	let local = image::planned(None, true, 0, "local", "").unwrap();
	let drawn = Drawing {
		png: Vec::new(),
		width: 512,
		height: 512,
		cost_usd: None,
		square: false,
		seconds: 9.57,
	};
	let record: serde_json::Value =
		serde_json::from_str(&report("images/fox.png", &local, &drawn)).unwrap();
	assert_eq!(
		record,
		json!({
			"engine": "local sd-turbo",
			"note": "you have not seen the image: do not say what it shows",
			"path": "images/fox.png",
			"price": "nothing to pay",
			"size": "512×512",
			"took": "9.6s",
		})
	);
	// A cloud image is priced by what it used, and a square asked for by default says why.
	let gpt = image::cloud::Cloud {
		base_url: "https://api.openai.com/v1".to_string(),
		api_key: "sk-not-a-key".to_string(),
		model: "gpt-image-1".to_string(),
	};
	let cloud = image::planned(Some(&gpt), true, 0, "cloud", "landscape").unwrap();
	let drawn = Drawing {
		png: Vec::new(),
		width: 1024,
		height: 1024,
		cost_usd: Some(0.01088),
		square: true,
		seconds: 21.4,
	};
	let record: serde_json::Value =
		serde_json::from_str(&report("images/teapot.png", &cloud, &drawn)).unwrap();
	assert_eq!(record["price"], "about $0.011");
	assert_eq!(record["size"], "1024×1024");
	assert_eq!(record["engine"], "cloud gpt-image-1");
	assert!(
		record["note"]
			.as_str()
			.unwrap()
			.starts_with("the service takes only a square")
	);
	// No price this can vouch for: the service's.
	let unpriced = Drawing {
		cost_usd: None,
		..drawn
	};
	let record: serde_json::Value =
		serde_json::from_str(&report("images/teapot.png", &cloud, &unpriced)).unwrap();
	assert_eq!(record["price"], "at the service's price");
}
