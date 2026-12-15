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
	refinery_base::sha256_hex(body)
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

/// The chat model that answers where nothing was named and none is here.
fn chat() -> &'static Model {
	first_chat()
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
	assert_eq!(
		ids,
		[
			"lfm2.5-1.2b-instruct",
			"qwen3-1.7b",
			"llama-3.2-3b-instruct",
			"qwen3-4b",
			"lfm2.5-vl-450m",
			"sd-turbo"
		]
	);
	assert_eq!(chat().bytes(), 730_895_168);
	assert_eq!(find("qwen3-1.7b").map(Model::bytes), Some(1_107_409_472));
	assert_eq!(
		find("llama-3.2-3b-instruct").map(Model::bytes),
		Some(2_019_377_696)
	);
	assert_eq!(find("qwen3-4b").map(Model::bytes), Some(2_497_280_256));
	assert_eq!(vision().bytes(), 902_225_610);
	assert_eq!(draw().bytes(), 2_580_060_470);
	assert_eq!(find("sd-turbo"), Some(draw()));
	assert_eq!(find("SD-Turbo"), None);
	assert_eq!(find("nope"), None);
	// Four chat models, smallest first, each of them the one file the engine is pointed at.
	assert_eq!(
		chats().map(|model| model.id).collect::<Vec<_>>(),
		[
			"lfm2.5-1.2b-instruct",
			"qwen3-1.7b",
			"llama-3.2-3b-instruct",
			"qwen3-4b"
		]
	);
	assert!(chats().all(|model| model.files.len() == 1));
	assert_eq!(find_chat("qwen3-4b"), find("qwen3-4b"));
	assert_eq!(find_chat("sd-turbo"), None);
	// The chat and vision files go where the release has them. The drawing model goes where
	// its engine looks, which names a file differently from its release.
	for model in [chat(), vision()] {
		for file in model.files {
			assert_eq!(file.at, file.url.rsplit('/').next().unwrap());
		}
	}
	let places: Vec<&str> = draw()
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
		source: Source::Catalog,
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
	install_in(&dir, model, &scratch.0.join("hf"), None, telling())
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
	install_in(&dir, model, &scratch.0.join("hf"), None, telling())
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
	.map(|error| error.to_string())
	.unwrap_or_default();
	assert!(
		error.to_string().contains("did not match the checksum"),
		"{error}"
	);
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
		source: Source::Catalog,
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
		dir_in(cache, draw()),
		PathBuf::from("/cache/image/models/sd-turbo")
	);
	assert_eq!(
		dir_in(cache, find("qwen3-4b").unwrap()),
		PathBuf::from("/cache/models/qwen3-4b")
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
	choice.choose(vision(), true);
	assert!(choice.wants(chat()) && choice.wants(vision()));
	choice.write(&path).unwrap();
	assert_eq!(Choice::read(&path), choice);
	let text = std::fs::read_to_string(&path).unwrap();
	assert_eq!(
		text,
		"version = 3\nwanted = [\n    \"lfm2.5-1.2b-instruct\",\n    \"lfm2.5-vl-450m\",\n]\n"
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
	choice.choose(vision(), false);
	assert!(!choice.wants(vision()));
	choice.write(&path).unwrap();
	assert_eq!(Choice::read(&path), choice);

	// A chat model named as the one that answers is kept with the choice, and is wanted.
	let qwen = find("qwen3-1.7b").unwrap();
	choice.answer_with(qwen);
	assert!(choice.wants(qwen));
	assert_eq!(choice.answering(), Some("qwen3-1.7b"));
	choice.write(&path).unwrap();
	assert_eq!(Choice::read(&path), choice);
	assert!(
		std::fs::read_to_string(&path)
			.unwrap()
			.contains("answer = \"qwen3-1.7b\"")
	);
	// Taken off, it is no longer the one that answers.
	choice.choose(qwen, false);
	assert_eq!(choice.answering(), None);
	choice.write(&path).unwrap();
	assert_eq!(Choice::read(&path), choice);

	// A file written before there was an answer to name reads as though none was named.
	std::fs::write(&path, "version = 1\nwanted = [\"qwen3-4b\"]\n").unwrap();
	let old = Choice::read(&path);
	assert_eq!(old.answering(), None);
	assert!(old.wants(find("qwen3-4b").unwrap()));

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

#[test]
fn the_chat_model_that_answers_is_the_one_named_or_the_first_one_here() {
	let nothing = Choice::default();
	// Nothing named and nothing here: the smallest.
	assert_eq!(answering_in(&nothing, |_| false).id, "lfm2.5-1.2b-instruct");
	// Nothing named: the first one that is here, in catalog order.
	assert_eq!(
		answering_in(&nothing, |model| model.id == "qwen3-4b").id,
		"qwen3-4b"
	);
	assert_eq!(
		answering_in(&nothing, |model| model.id == "qwen3-4b"
			|| model.id == "qwen3-1.7b")
		.id,
		"qwen3-1.7b"
	);
	// Named: it answers whether or not it is here yet.
	let mut named = Choice::default();
	named.answer_with(find("qwen3-4b").unwrap());
	assert_eq!(answering_in(&named, |_| false).id, "qwen3-4b");
	assert_eq!(
		answering_in(&named, |model| model.id == "lfm2.5-1.2b-instruct").id,
		"qwen3-4b"
	);
	// A name that is not a chat model is not one that answers.
	named.answer = Some("sd-turbo".to_string());
	assert_eq!(answering_in(&named, |_| false).id, "lfm2.5-1.2b-instruct");
	// Taken off, it is no longer the one that answers.
	named.answer_with(find("qwen3-4b").unwrap());
	named.choose(find("qwen3-4b").unwrap(), false);
	assert_eq!(named.answering(), None);
	assert!(!named.wants(find("qwen3-4b").unwrap()));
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
		source: Source::Catalog,
	}));
	let mut told = Vec::new();
	let line = with_slot(
		model,
		install_in(&dir, model, &scratch.0.join("hf"), None, |progress| {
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

/// A hit of the search, as the Hub's own answers are: `moe` is what the repository's name tells
/// of its active count, `None` for a dense model.
fn a_hit(
	repo: &str,
	publisher: &str,
	title: &str,
	architecture: &str,
	parameters: u64,
	moe: Option<Option<u64>>,
	files: &[(&str, u64)],
) -> crate::hub::Hit {
	let mut quants: Vec<crate::hub::Quant> = files
		.iter()
		.map(|(file, bytes)| crate::hub::Quant {
			file: (*file).to_string(),
			bytes: *bytes,
			sha256: "0d".repeat(32),
		})
		.collect();
	quants.sort_by_key(|quant| quant.bytes);
	crate::hub::Hit {
		repo: repo.to_string(),
		publisher: publisher.to_string(),
		title: title.to_string(),
		revision: "e4d4bafdfb96a411a163846265362aceb0b9c63a".to_string(),
		downloads: 100,
		license: Some("apache-2.0".to_string()),
		architecture: architecture.to_string(),
		parameters,
		moe,
		context_length: 40_960,
		quants,
	}
}

/// A model picked the way the screen picks one: the default quant of a hit of the search.
fn a_picked() -> Picked {
	let hit = a_hit(
		"Qwen/Qwen3-1.7B-GGUF",
		"unsloth",
		"Qwen3-1.7B-GGUF",
		"qwen3",
		1_720_574_976,
		None,
		&[("Qwen3-1.7B-Q4_K_M.gguf", 1_107_409_472)],
	);
	hub_pick(
		&hit,
		hit.quant("Qwen3-1.7B-Q4_K_M.gguf")
			.expect("the file is offered"),
	)
}

#[test]
fn a_hit_and_its_file_are_picked_named_and_said_for_the_screen() {
	// A mixture-of-experts model whose name tells its active count.
	let hit = a_hit(
		"Qwen/Qwen3-30B-A3B-GGUF",
		"Qwen",
		"Qwen3-30B-A3B-GGUF",
		"qwen3moe",
		30_538_673_152,
		Some(Some(3_000_000_000)),
		&[("Qwen3-30B-A3B-Q4_K_M.gguf", 18_635_539_968)],
	);
	let quant = hit.quant("Qwen3-30B-A3B-Q4_K_M.gguf").unwrap();
	let picked = hub_pick(&hit, quant);
	assert_eq!(
		picked.id,
		"Qwen/Qwen3-30B-A3B-GGUF@Qwen3-30B-A3B-Q4_K_M.gguf"
	);
	assert_eq!(picked.title, "Qwen3-30B-A3B (Q4_K_M)");
	assert_eq!(
		picked.blurb,
		"30B in 3B active · mixture of experts · from Qwen"
	);
	assert_eq!(picked.repository, "Qwen/Qwen3-30B-A3B-GGUF");
	assert_eq!(picked.revision, "e4d4bafdfb96a411a163846265362aceb0b9c63a");
	assert_eq!(picked.file, "Qwen3-30B-A3B-Q4_K_M.gguf");
	assert_eq!(picked.bytes, 18_635_539_968);
	assert_eq!(picked.active, Some(3_000_000_000));
	assert_eq!(picked.context_length, 40_960);

	// One whose name tells no active count: the same saying, without the `in`.
	let unnamed = a_hit(
		"Qwen/Qwen3-Next-80B-GGUF",
		"Qwen",
		"Qwen3-Next-80B-GGUF",
		"qwen3next",
		80_800_000_000,
		Some(None),
		&[("other.gguf", 10)],
	);
	let picked = hub_pick(&unnamed, unnamed.quant("other.gguf").unwrap());
	// A file not named for the model is the title, as the file spells it.
	assert_eq!(picked.title, "other");
	assert_eq!(picked.blurb, "80B · mixture of experts · from Qwen");
	assert_eq!(picked.active, None);

	// A dense model says only how large it is and who published it.
	let dense = a_hit(
		"unsloth/Qwen3-1.7B-GGUF",
		"unsloth",
		"Qwen3-1.7B-GGUF",
		"qwen3",
		1_720_574_976,
		None,
		&[("Qwen3-1.7B-Q4_K_M.gguf", 1_107_409_472)],
	);
	let picked = hub_pick(&dense, dense.quant("Qwen3-1.7B-Q4_K_M.gguf").unwrap());
	assert_eq!(picked.title, "Qwen3-1.7B (Q4_K_M)");
	assert_eq!(picked.blurb, "1.7B · from unsloth");
	assert_eq!(picked.active, Some(1_720_574_976));
}

#[test]
fn a_file_from_before_the_picking_reads_without_any_and_a_new_one_says_three() {
	let scratch = Scratch::new("versions");
	let path = state_in(&scratch.0);
	// A file of the last shape: nothing was picked, and nothing reads as picked.
	std::fs::write(&path, "version = 2\nwanted = [\"qwen3-4b\"]\n").unwrap();
	let read = Choice::read(&path);
	assert_eq!(read.version, 2);
	assert!(read.picked.is_empty());
	assert!(read.wants(find("qwen3-4b").unwrap()));

	let mut choice = Choice::default();
	choice.pick(a_picked());
	choice.write(&path).unwrap();
	assert_eq!(Choice::read(&path), choice);
	assert!(
		std::fs::read_to_string(&path)
			.unwrap()
			.starts_with("version = 3\n"),
		"{}",
		std::fs::read_to_string(&path).unwrap()
	);
	// The picking is in the file, and the model with it.
	let read = Choice::read(&path);
	assert_eq!(read.picked, vec![a_picked()]);
	assert!(read.wanted.iter().any(|id| *id == a_picked().id));

	// Picked again, with other bytes under the same id, the earlier one is replaced, not added.
	let mut second = a_picked();
	second.bytes += 1;
	choice.pick(second);
	assert_eq!(choice.picked.len(), 1);
	assert_eq!(choice.picked[0].bytes, a_picked().bytes + 1);
}

#[test]
fn a_picked_model_is_in_the_table_after_the_catalogue_and_sits_under_picked() {
	let scratch = Scratch::new("picked");
	let data = scratch.0.join("data");
	let cache = scratch.0.join("cache");
	std::fs::create_dir_all(&data).unwrap();
	let picked = a_picked();
	// Recorded the way the screen records one: into the choice of the data directory handed in.
	let mut choice = Choice::read(&state_in(&data));
	choice.pick(picked.clone());
	choice.write(&state_in(&data)).unwrap();

	let table = all_in(&data, &cache);
	assert_eq!(table.len(), MODELS.len() + 1);
	assert_eq!(&table[..MODELS.len()], MODELS, "the catalogue comes first");
	let model = find_in(table, &picked.id).unwrap();
	assert_eq!(model.id, picked.id);
	assert!(is_picked(model));
	assert_eq!(model.kind, Kind::Chat);
	assert_eq!(model.files.len(), 1);
	assert_eq!(model.files[0].at, picked.file);
	assert_eq!(model.files[0].bytes, picked.bytes);
	// Under `picked/`, named for its repository: no catalogue model ever collides with it.
	assert_eq!(
		dir_in(&cache, model).join(model.files[0].at),
		cache
			.join("models")
			.join("picked")
			.join("Qwen--Qwen3-1.7B-GGUF")
			.join("Qwen3-1.7B-Q4_K_M.gguf")
	);
	// The table is kept while the file says the same of the picked, and read again when it does
	// not: what is read here is the same table, whichever of the parallel tests read it last.
	assert_eq!(all_in(&data, &cache).len(), MODELS.len() + 1);

	// Taken out of the file, it is gone from the table, and the catalogue is as it was.
	let mut choice = Choice::read(&state_in(&data));
	choice.unpick(&picked.id);
	choice.write(&state_in(&data)).unwrap();
	let table = all_in(&data, &cache);
	assert_eq!(table.len(), MODELS.len());
	assert_eq!(find_in(table, &picked.id), None);
}

#[test]
fn taking_a_picked_model_back_out_unchooses_it() {
	let mut choice = Choice::default();
	let picked = a_picked();
	choice.pick(picked.clone());
	choice.answer = Some(picked.id.clone());
	assert_eq!(choice.answering(), Some(picked.id.as_str()));

	choice.unpick(&picked.id);
	assert!(choice.picked.is_empty());
	assert!(!choice.wanted.iter().any(|kept| kept == &picked.id));
	assert_eq!(choice.answering(), None);

	// A catalogue model named as the one that answers is untouched by it.
	choice.answer_with(find("qwen3-4b").unwrap());
	choice.unpick(&picked.id);
	assert_eq!(choice.answering(), Some("qwen3-4b"));
	assert!(choice.wants(find("qwen3-4b").unwrap()));
}

#[tokio::test]
async fn a_file_the_standard_hugging_face_cache_has_is_linked_into_place() {
	let body: Vec<u8> = (0..100_000u32).map(|n| n as u8).collect();
	let scratch = Scratch::new("hub-cache");
	let url = leak(
		"https://huggingface.co/Qwen/Qwen3-1.7B-GGUF/resolve/e4d4bafdfb96a411a163846265362aceb0b9c63a/Qwen3-1.7B-Q4_K_M.gguf"
			.to_string(),
	);
	let file = pinned(url, "Qwen3-1.7B-Q4_K_M.gguf", &body);
	let model: &'static Model = Box::leak(Box::new(Model {
		id: "Qwen/Qwen3-1.7B-GGUF@Qwen3-1.7B-Q4_K_M.gguf",
		kind: Kind::Chat,
		title: "Qwen3-1.7B (Q4_K_M)",
		blurb: "",
		files: Box::leak(vec![file].into_boxed_slice()),
		source: Source::HuggingFace,
	}));
	let dir = scratch
		.0
		.join("models")
		.join("picked")
		.join("Qwen--Qwen3-1.7B-GGUF");
	let hub = scratch.0.join("huggingface").join("hub");
	let snapshots = hub.join("models--Qwen--Qwen3-1.7B-GGUF").join("snapshots");
	let snapshot = snapshots.join("e4d4bafdfb96a411a163846265362aceb0b9c63a");
	std::fs::create_dir_all(&snapshot).unwrap();
	std::fs::write(snapshot.join(file.at), &body).unwrap();

	adopt_hub(&dir, model, &hub).await;
	assert!(installed_in(&dir, model));
	assert_eq!(std::fs::read(dir.join(file.at)).unwrap(), body);

	// One of the right length with the wrong sum is not the file: left for the download.
	let elsewhere = scratch.0.join("models").join("other");
	std::fs::write(snapshot.join(file.at), vec![7; body.len()]).unwrap();
	adopt_hub(&elsewhere, model, &hub).await;
	assert!(!elsewhere.join(file.at).exists());

	// Where the cache holds it under another snapshot all the same, that one is taken.
	let second = snapshots.join("second-snapshot");
	std::fs::create_dir_all(&second).unwrap();
	std::fs::write(second.join(file.at), &body).unwrap();
	adopt_hub(&elsewhere, model, &hub).await;
	assert!(installed_in(&elsewhere, model));
}
