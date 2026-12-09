use super::*;

use std::{
	io::{Read, Write},
	sync::{
		Arc,
		atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
	},
};

static SCRATCHES: AtomicU64 = AtomicU64::new(0);

/// A directory of this test's own, removed when it is done with.
struct Scratch(PathBuf);

impl Scratch {
	fn new(tag: &str) -> Self {
		let dir = std::env::temp_dir().join(format!(
			"refinery-models-{tag}-{}-{}",
			std::process::id(),
			SCRATCHES.fetch_add(1, SeqCst)
		));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).unwrap();
		Self(dir)
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

/// A server on this machine that answers `GET /file` with `body`: in a range when one is asked
/// for. It counts the requests it gets.
fn serve(body: Arc<Vec<u8>>) -> (String, Arc<AtomicUsize>) {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
	let url = format!("http://{}/file", listener.local_addr().unwrap());
	let asks = Arc::new(AtomicUsize::new(0));
	let counted = asks.clone();
	std::thread::spawn(move || {
		for stream in listener.incoming().take(8) {
			let mut stream = stream.unwrap();
			let mut request = [0; 1024];
			let read = stream.read(&mut request).unwrap_or(0);
			let text = String::from_utf8_lossy(&request[..read]).into_owned();
			counted.fetch_add(1, SeqCst);
			let range = text.lines().find_map(|line| {
				let value = line.strip_prefix("range: bytes=")?;
				let from: usize = value.trim_end_matches('-').parse().ok()?;
				Some(from)
			});
			let (status, slice): (&str, &[u8]) = match range {
				Some(from) if from == body.len() => ("416 Range Not Satisfiable", &[]),
				Some(from) => ("206 Partial Content", &body[from..]),
				None => ("200 OK", &body[..]),
			};
			write!(
				stream,
				"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
				slice.len()
			)
			.unwrap();
			stream.write_all(slice).unwrap();
		}
	});
	(url, asks)
}

fn sha256(body: &[u8]) -> String {
	hex(ring::digest::digest(&SHA256, body).as_ref())
}

/// `body` as a pinned file of a model, served on this machine.
fn pinned(leaked: &'static str, at: &'static str, body: &[u8]) -> File {
	File {
		at,
		url: leaked,
		bytes: body.len() as u64,
		sha256: Box::leak(sha256(body).into_boxed_str()),
	}
}

fn leak(url: String) -> &'static str {
	Box::leak(url.into_boxed_str())
}

fn put(dir: &Path, file: &File, body: &[u8]) {
	let path = dir.join(file.at);
	std::fs::create_dir_all(path.parent().unwrap()).unwrap();
	std::fs::write(path, body).unwrap();
}

fn chat() -> &'static Model {
	by(Kind::Chat)
}

#[test]
fn every_model_is_pinned_file_by_file() {
	let mut ids = Vec::new();
	for model in MODELS {
		assert!(!ids.contains(&model.id), "{} twice", model.id);
		ids.push(model.id);
		assert!(!model.files.is_empty(), "{}", model.id);
		for file in model.files {
			assert!(file.bytes > 0, "{}", file.at);
			assert!(
				file.url.starts_with("https://huggingface.co/"),
				"{}",
				file.url
			);
			assert!(file.at.is_ascii(), "{}", file.at);
			assert_eq!(file.sha256.len(), 64, "{}", file.at);
			assert!(
				file.sha256
					.chars()
					.all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
				"{}",
				file.at
			);
		}
	}
	assert_eq!(ids, ["lfm2.5-1.2b-instruct", "lfm2.5-vl-450m", "sd-turbo"]);
	assert_eq!(chat().bytes(), 730_895_168);
	assert_eq!(by(Kind::Vision).bytes(), 902_225_610);
	assert_eq!(by(Kind::Draw).bytes(), 2_580_060_470);
	assert_eq!(find("sd-turbo"), Some(by(Kind::Draw)));
	assert_eq!(find("SD-Turbo"), None);
	assert_eq!(find("nope"), None);
	// The chat and vision files go where the release has them. The drawing model goes where
	// its engine looks, which names a file differently from its release.
	for model in [chat(), by(Kind::Vision)] {
		for file in model.files {
			assert_eq!(file.at, file.url.rsplit('/').next().unwrap());
		}
	}
	let places: Vec<&str> = by(Kind::Draw)
		.files
		.iter()
		.map(|file| file.at.split('/').next().unwrap())
		.collect();
	assert_eq!(places, ["unet", "vae", "text_encoder"]);
}

#[test]
fn a_model_is_here_when_every_file_of_it_is_whole() {
	let scratch = Scratch::new("here");
	let dir = scratch.0.join("models").join(chat().id);
	assert!(!installed_in(&dir, chat()));
	assert_eq!(outstanding_in(&dir, chat()), chat().bytes());
	std::fs::create_dir_all(&dir).unwrap();
	let file = chat().files[0];
	// A file of the wrong length is not it.
	put(&dir, &file, b"short");
	assert!(!installed_in(&dir, chat()));
	assert_eq!(outstanding_in(&dir, chat()), chat().bytes());
	// A file too long is not it either.
	let long = vec![0; file.bytes as usize + 1];
	put(&dir, &file, &long);
	assert!(!installed_in(&dir, chat()));
	put(&dir, &file, &long[..file.bytes as usize]);
	assert!(installed_in(&dir, chat()));
	assert_eq!(outstanding_in(&dir, chat()), 0);
}

#[tokio::test]
async fn each_file_is_fetched_once_and_its_progress_is_told() {
	let body: Vec<u8> = (0..300_000u32).map(|n| n as u8).collect();
	let (url, asks) = serve(Arc::new(body.clone()));
	let scratch = Scratch::new("fetch");
	let dir = scratch.0.join("models").join("x");
	let files: &'static [File] =
		Box::leak(vec![pinned(leak(url.clone()), "model.bin", &body)].into_boxed_slice());
	let model: &'static Model = Box::leak(Box::new(Model {
		id: "x",
		kind: Kind::Chat,
		title: "X",
		blurb: "",
		files,
	}));
	// What is told of the download, kept where a closure can reach it.
	let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
	let telling = || {
		let heard = heard.clone();
		move |progress: Progress| {
			heard
				.lock()
				.unwrap_or_else(|error| error.into_inner())
				.push((progress.file.at, progress.done, progress.total));
		}
	};
	install_in(&dir, model, &scratch.0.join("hf"), telling())
		.await
		.unwrap();
	assert_eq!(std::fs::read(dir.join("model.bin")).unwrap(), body);
	assert_eq!(asks.load(SeqCst), 1);
	// Said at the end, and only whole.
	let told = heard.lock().unwrap().clone();
	assert_eq!(
		told.last(),
		Some(&("model.bin", body.len() as u64, body.len() as u64))
	);
	assert!(told.iter().all(|(_, done, total)| done <= total));
	// There, it is neither asked for nor told of again.
	install_in(&dir, model, &scratch.0.join("hf"), telling())
		.await
		.unwrap();
	assert_eq!(asks.load(SeqCst), 1);
	assert_eq!(heard.lock().unwrap().len(), told.len());
}

#[tokio::test]
async fn what_does_not_match_its_checksum_is_not_kept() {
	let body = b"not what the release says".to_vec();
	let (url, _) = serve(Arc::new(body.clone()));
	let scratch = Scratch::new("bad");
	let dir = scratch.0.join("models").join("x");
	let mut file = pinned(leak(url), "model.bin", &body);
	// The file is pinned to something else.
	let File { ref mut sha256, .. } = file;
	*sha256 = "0000000000000000000000000000000000000000000000000000000000000000";
	let error = fetch_files_in(
		&dir,
		chat(),
		Box::leak(vec![file].into_boxed_slice()),
		&mut |_| {},
	)
	.await
	.err()
	.unwrap_or_default();
	assert!(error.contains("did not match the checksum"), "{error}");
	assert!(!dir.join("model.bin").exists());
}

#[tokio::test]
async fn a_file_the_engine_fetched_before_is_linked_into_place() {
	let body: Vec<u8> = (0..100_000u32).map(|n| n as u8).collect();
	let scratch = Scratch::new("adopt");
	let url = leak("https://huggingface.co/Some/Model/resolve/abc/model.bin".to_string());
	let file = pinned(url, "model.bin", &body);
	let model: &'static Model = Box::leak(Box::new(Model {
		id: "x",
		kind: Kind::Chat,
		title: "X",
		blurb: "",
		files: Box::leak(vec![file].into_boxed_slice()),
	}));
	let dir = scratch.0.join("models").join("x");
	let hf = scratch.0.join("hf");
	// The engine's cache holds the file under its sum.
	let blobs = hf.join("models--Some--Model").join("blobs");
	std::fs::create_dir_all(&blobs).unwrap();
	std::fs::write(blobs.join(file.sha256), &body).unwrap();
	adopt(&dir, model, &hf).await;
	assert!(installed_in(&dir, model));
	assert_eq!(std::fs::read(dir.join("model.bin")).unwrap(), body);

	// A blob that is not the file is not taken, whether it is another length or, whole, other
	// bytes. Nothing is fetched in its place by this step.
	let elsewhere = scratch.0.join("models").join("y");
	std::fs::write(blobs.join(file.sha256), b"something else under that name").unwrap();
	adopt(&elsewhere, model, &hf).await;
	assert!(!elsewhere.join("model.bin").exists());
	std::fs::write(blobs.join(file.sha256), vec![7; body.len()]).unwrap();
	adopt(&elsewhere, model, &hf).await;
	assert!(!elsewhere.join("model.bin").exists());
}

#[test]
fn a_repository_is_read_from_a_file_s_url() {
	assert_eq!(
		repo_of("https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/abc/config.json"),
		Some("LiquidAI/LFM2.5-VL-450M")
	);
	assert_eq!(repo_of("https://example.com/x/resolve/a/b"), None);
	// Where the engine keeps it.
	assert_eq!(
		Path::new("/cache/hf").join(format!(
			"models--{}",
			repo_of(chat().files[0].url).unwrap().replace('/', "--")
		)),
		PathBuf::from("/cache/hf/models--LiquidAI--LFM2.5-1.2B-Instruct-GGUF")
	);
	assert_eq!(repo_of("https://huggingface.co/a/b/blob/main/c"), None);
	assert_eq!(
		repo_of(chat().files[0].url),
		Some("LiquidAI/LFM2.5-1.2B-Instruct-GGUF")
	);
}

#[test]
fn the_model_is_kept_where_the_engine_looks_for_it() {
	let cache = Path::new("/cache");
	assert_eq!(
		dir_in(cache, chat()),
		PathBuf::from("/cache/models/lfm2.5-1.2b-instruct")
	);
	assert_eq!(
		dir_in(cache, by(Kind::Draw)),
		PathBuf::from("/cache/image/models/sd-turbo")
	);
}

#[test]
fn taking_a_model_off_removes_its_directory_and_nothing_else() {
	let scratch = Scratch::new("remove");
	let dir = scratch.0.join("models").join(chat().id);
	put(&dir, &chat().files[0], &[0; 16]);
	let kept = scratch.0.join("models").join("else");
	std::fs::create_dir_all(&kept).unwrap();
	remove_in(&dir).unwrap();
	assert!(!dir.exists());
	assert!(kept.exists());
	// What is not there is gone already.
	remove_in(&dir).unwrap();
}

#[test]
fn a_choice_is_kept_in_a_file_and_read_back() {
	let scratch = Scratch::new("choice");
	let path = state_in(&scratch.0);
	// Nothing kept yet: nothing has been chosen.
	assert_eq!(Choice::read(&path), Choice::default());
	assert!(!Choice::read(&path).wants(chat()));

	let mut choice = Choice::default();
	choice.choose(chat(), true);
	choice.choose(by(Kind::Vision), true);
	assert!(choice.wants(chat()) && choice.wants(by(Kind::Vision)));
	choice.write(&path).unwrap();
	assert_eq!(Choice::read(&path), choice);
	let text = std::fs::read_to_string(&path).unwrap();
	assert_eq!(
		text,
		"version = 1\nwanted = [\n    \"lfm2.5-1.2b-instruct\",\n    \"lfm2.5-vl-450m\",\n]\n"
	);
	// Chosen again, a model is named once.
	choice.choose(chat(), true);
	assert_eq!(
		choice.wanted,
		[
			"lfm2.5-vl-450m".to_string(),
			"lfm2.5-1.2b-instruct".to_string()
		]
	);
	// Unchosen, it is not wanted.
	choice.choose(by(Kind::Vision), false);
	assert!(!choice.wants(by(Kind::Vision)));
	choice.write(&path).unwrap();
	assert_eq!(Choice::read(&path), choice);

	// A file that says nothing of the models, or nothing at all, chooses nothing.
	std::fs::write(&path, "version = 1\n").unwrap();
	assert_eq!(Choice::read(&path).wanted, Vec::<String>::new());
	std::fs::write(&path, "not toml at all [").unwrap();
	assert_eq!(Choice::read(&path), Choice::default());
	assert!(
		!path.with_extension("toml.new").exists(),
		"the file beside it is gone"
	);
}

#[tokio::test]
async fn a_download_in_a_job_is_drawn_from_one_place_until_it_ends() {
	let body: Vec<u8> = (0..300_000u32).map(|n| n as u8).collect();
	let (url, _) = serve(Arc::new(body.clone()));
	let scratch = Scratch::new("slot");
	let dir = scratch.0.join("models").join("x");
	let files: &'static [File] =
		Box::leak(vec![pinned(leak(url), "model.bin", &body)].into_boxed_slice());
	let model: &'static Model = Box::leak(Box::new(Model {
		id: "x",
		kind: Kind::Chat,
		title: "X",
		blurb: "",
		files,
	}));
	let mut told = Vec::new();
	let line = with_slot(
		model,
		install_in(&dir, model, &scratch.0.join("hf"), |progress| {
			told.push(downloading());
			remember(progress);
		}),
	)
	.await
	.unwrap();
	// Nothing was going on before, and nothing is after.
	assert_eq!(told.first(), Some(&None));
	assert!(downloading().is_none());
	assert_eq!(line, "X is here: 0 MB in 1 file");
	// While the download went on, it said how far it had got, and whole at the end.
	remember(Progress {
		model,
		file: &model.files[0],
		done: 12,
		total: body.len() as u64,
	});
	let far = downloading().expect("a download is going on");
	assert_eq!((far.done, far.total), (12, body.len() as u64));
	assert_eq!(far.model.id, "x");
	*slot() = None;
	assert!(downloading().is_none());
}

#[test]
fn a_size_is_read_as_a_person_reads_it() {
	assert_eq!(size(0), "0 MB");
	assert_eq!(size(730_895_168), "731 MB");
	assert_eq!(size(902_225_610), "902 MB");
	assert_eq!(size(2_580_060_470), "2.6 GB");
}
