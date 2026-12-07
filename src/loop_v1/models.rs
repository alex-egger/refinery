//! The models this machine can run, and which of them are here.
//!
//! Three, each a set of files pinned to what its release says of them, how long each one is and
//! what it hashes to. A download is kept only when it is the file it says it is, and one that was
//! cut short is gone on with:
//!
//! - `lfm2.5-1.2b-instruct`, the chat model: what answers when there is no API key, served by
//!   mistral.rs ([`crate::loop_v1::local`]).
//! - `lfm2.5-vl-450m`, the vision model: what reads a picture for the chat model
//!   ([`crate::loop_v1::vision`]).
//! - `sd-turbo`, what `image_gen` draws with ([`crate::loop_v1::image`]).
//!
//! Which ones were chosen is kept in a small file, so that the question is asked on the first run
//! and not again, and a model that was chosen and is not here yet is fetched without asking.

use std::{
	future::Future,
	path::{Path, PathBuf},
	sync::{
		Mutex,
		atomic::{AtomicBool, Ordering},
	},
};

use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use crate::loop_v1::image::fetch::{self, Pinned};

pub(crate) use refinery_base::cache_dir;

/// What a model is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
	/// What answers when there is no API key.
	Chat,
	/// What reads a picture for the chat model.
	Vision,
	/// What `image_gen` draws with.
	Draw,
}

/// One file of a model as its release publishes it: where it is put under the model's directory,
/// where it comes from, how long it is, and what it must hash to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct File {
	pub at: &'static str,
	pub url: &'static str,
	pub bytes: u64,
	pub sha256: &'static str,
}

/// A model this machine can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Model {
	pub id: &'static str,
	pub kind: Kind,
	/// What it is called on screen.
	pub title: &'static str,
	/// What it is for, in a few words.
	pub blurb: &'static str,
	pub files: &'static [File],
}

/// Liquid's chat model, as one file quantised to Q4_K_M, at the one commit its checksum is of.
const CHAT_FILE: File = File {
	at: "LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
	url: "https://huggingface.co/LiquidAI/LFM2.5-1.2B-Instruct-GGUF/resolve/8ed288026e23958ad9dfa92d53ed773a8eee7125/LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
	bytes: 730_895_168,
	sha256: "b1b3de114215d9507409a662a501a631095a479a419584e8a2ded6304b19b4f5",
};

/// Liquid's vision model, at the one commit its checksums are of: the files the engine reads.
const VISION_REPO: &str = "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba";
const VISION_FILES: [File; 7] = [
	File {
		at: "config.json",
		url: "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba/config.json",
		bytes: 2_373,
		sha256: "ab0de32d57b83b8b0cbb4526e096cf1e8adc1d8b6a09cb55df38597866eae53f",
	},
	File {
		at: "processor_config.json",
		url: "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba/processor_config.json",
		bytes: 828,
		sha256: "622b75b531b3f49b1cdf4f90626c34e5ffb4f8bba2b8637807af0462398ae718",
	},
	File {
		at: "tokenizer_config.json",
		url: "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba/tokenizer_config.json",
		bytes: 829,
		sha256: "aed83606e95db808fc4d5312bf117605360e770bfef5a6028c348c3981ce143a",
	},
	File {
		at: "chat_template.jinja",
		url: "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba/chat_template.jinja",
		bytes: 3_836,
		sha256: "309e586e2eda3d7f2db1e2a045bfb07f4c83798b23f7ac587954426302d508e9",
	},
	File {
		at: "generation_config.json",
		url: "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba/generation_config.json",
		bytes: 136,
		sha256: "40d17f9ec64c97e8fd5400540960b6a9761ed6d6acc0b1ab6a6656055e4755b3",
	},
	File {
		at: "tokenizer.json",
		url: "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba/tokenizer.json",
		bytes: 4_733_040,
		sha256: "f3910942aa907c48b0cc20ec426ee38bfa8dcda8feecf035ced981918cb30f14",
	},
	File {
		at: "model.safetensors",
		url: "https://huggingface.co/LiquidAI/LFM2.5-VL-450M/resolve/fc6221ca597f3315e4f82fc2df606783267b34ba/model.safetensors",
		bytes: 897_484_568,
		sha256: "2f6deb5dd43707de5cfe3c59470d3bccf4c3112a810a74570499f4728d412eea",
	},
];

/// Stability's SD-Turbo, at the one commit its checksums are of. It has a licence of its own,
/// free to use for research and most other ends; for commercial use, see
/// <https://stability.ai/license>.
const DRAW_REPO: &str = "https://huggingface.co/stabilityai/sd-turbo/resolve/b261bac6fd2cf515557d5d0707481eafa0485ec2";
/// The three files the model is made of, where the engine looks for them (the diffusers layout).
const DRAW_FILES: [File; 3] = [
	File {
		at: "unet/diffusion_pytorch_model.safetensors",
		url: "https://huggingface.co/stabilityai/sd-turbo/resolve/b261bac6fd2cf515557d5d0707481eafa0485ec2/unet/diffusion_pytorch_model.fp16.safetensors",
		bytes: 1_731_904_736,
		sha256: "40ec400881e27d1376c7c95c5bd495f407b33756e80eb6365e301c33a07af6e5",
	},
	File {
		at: "vae/diffusion_pytorch_model.safetensors",
		url: "https://huggingface.co/stabilityai/sd-turbo/resolve/b261bac6fd2cf515557d5d0707481eafa0485ec2/vae/diffusion_pytorch_model.fp16.safetensors",
		bytes: 167_335_342,
		sha256: "3e4c08995484ee61270175e9e7a072b66a6e4eeb5f0c266667fe1f45b90daf9a",
	},
	File {
		at: "text_encoder/model.safetensors",
		url: "https://huggingface.co/stabilityai/sd-turbo/resolve/b261bac6fd2cf515557d5d0707481eafa0485ec2/text_encoder/model.fp16.safetensors",
		bytes: 680_820_392,
		sha256: "bc1827c465450322616f06dea41596eac7d493f4e95904dcb51f0fc745c4e13f",
	},
];

/// Every model, in the order the first run offers them.
pub(crate) const MODELS: &[Model] = &[
	Model {
		id: "lfm2.5-1.2b-instruct",
		kind: Kind::Chat,
		title: "LFM2.5-1.2B-Instruct",
		blurb: "answers with no key",
		files: &[CHAT_FILE],
	},
	Model {
		id: "lfm2.5-vl-450m",
		kind: Kind::Vision,
		title: "LFM2.5-VL-450M",
		blurb: "reads pictures",
		files: &VISION_FILES,
	},
	Model {
		id: "sd-turbo",
		kind: Kind::Draw,
		title: "SD-Turbo",
		blurb: "draws pictures",
		files: &DRAW_FILES,
	},
];

/// The model with this id, as `/models install <id>` names it.
pub(crate) fn find(id: &str) -> Option<&'static Model> {
	MODELS.iter().find(|model| model.id == id)
}

/// The one model there is of a kind.
pub(crate) fn by(kind: Kind) -> &'static Model {
	MODELS
		.iter()
		.find(|model| model.kind == kind)
		.expect("each kind has a model")
}

impl Model {
	/// How many bytes the whole model is.
	pub fn bytes(&self) -> u64 {
		self.files.iter().map(|file| file.bytes).sum()
	}
}

/// The directory a model's files are kept in, under the cache.
pub(crate) fn dir_in(cache: &Path, model: &Model) -> PathBuf {
	match model.kind {
		Kind::Draw => cache.join("image").join("models").join(model.id),
		_ => cache.join("models").join(model.id),
	}
}

/// The model's directory on this machine, for a user who has a home.
pub(crate) fn dir(model: &Model) -> Option<PathBuf> {
	cache_dir().map(|cache| dir_in(&cache, model))
}

fn no_home() -> String {
	"no home directory: the models live in ~/.cache/refinery".to_string()
}

/// The chat model's file, where the engine is pointed at it. It is one file.
pub(crate) fn chat_file() -> Result<PathBuf, String> {
	let model = by(Kind::Chat);
	Ok(dir(model).ok_or_else(no_home)?.join(model.files[0].at))
}

/// The vision model's directory, where the engine is pointed at it.
pub(crate) fn vision_dir() -> Result<PathBuf, String> {
	dir(by(Kind::Vision)).ok_or_else(no_home)
}

/// Whether every file of the model is in `dir`, whole.
pub(crate) fn installed_in(dir: &Path, model: &Model) -> bool {
	model
		.files
		.iter()
		.all(|file| fetch::whole(&dir.join(file.at), file.bytes))
}

/// Whether the model is on this machine.
pub(crate) fn installed(model: &Model) -> bool {
	dir(model).is_some_and(|dir| installed_in(&dir, model))
}

/// How many bytes are left to fetch before the model is here.
pub(crate) fn outstanding_in(dir: &Path, model: &Model) -> u64 {
	model
		.files
		.iter()
		.filter(|file| !fetch::whole(&dir.join(file.at), file.bytes))
		.map(|file| file.bytes)
		.sum()
}

/// How far the download of one file of a model has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Progress {
	pub model: &'static Model,
	pub file: &'static File,
	/// The bytes down so far, of `total`.
	pub done: u64,
	pub total: u64,
}

/// Put `model` on this machine in `dir`. A file the engine fetched for an earlier version of
/// refinery sits in its cache under `hf`, and is put in place from there where it is the file; the
/// rest is fetched, and how far each one has got is told as it comes down.
pub(crate) async fn install_in(
	dir: &Path,
	model: &'static Model,
	hf: &Path,
	tell: impl FnMut(Progress) + Send,
) -> Result<(), String> {
	adopt(dir, model, hf).await;
	fetch_files_in(dir, model, model.files, &mut { tell }).await
}

/// The model on this machine, in its place under the cache.
pub(crate) async fn install(
	model: &'static Model,
	tell: impl FnMut(Progress) + Send,
) -> Result<(), String> {
	let cache = cache_dir().ok_or_else(no_home)?;
	install_in(&dir_in(&cache, model), model, &cache.join("hf"), tell).await
}

/// Each of `files` fetched into `dir` unless it is there already.
async fn fetch_files_in(
	dir: &Path,
	model: &'static Model,
	files: &'static [File],
	tell: &mut (dyn FnMut(Progress) + Send),
) -> Result<(), String> {
	for file in files {
		let dest = dir.join(file.at);
		fetch::to_file_telling(
			&Pinned {
				url: file.url,
				bytes: file.bytes,
				sha256: file.sha256,
			},
			&dest,
			|done, total| {
				tell(Progress {
					model,
					file,
					done,
					total,
				})
			},
		)
		.await?;
	}
	Ok(())
}

/// A file of `model` that an earlier version of refinery had the engine fetch is in its cache as
/// `models--<org>--<name>/blobs/<sum>`. Where that is the file, whole and hashing to what it must,
/// it is linked into place rather than fetched again. Anything else is left for the download.
async fn adopt(dir: &Path, model: &Model, hf: &Path) {
	for file in model.files {
		let dest = dir.join(file.at);
		if fetch::whole(&dest, file.bytes) {
			continue;
		}
		let Some(repo) = repo_of(file.url) else {
			continue;
		};
		let blob = hf
			.join(format!("models--{}", repo.replace('/', "--")))
			.join("blobs")
			.join(file.sha256);
		if !fetch::whole(&blob, file.bytes) {
			continue;
		}
		if let Some(parent) = dest.parent() {
			let _ = std::fs::create_dir_all(parent);
		}
		// Linked, so the two copies are one file; copied where the cache is on another disk.
		let placed = std::fs::hard_link(&blob, &dest)
			.or_else(|_| std::fs::copy(&blob, &dest).map(|_| ()));
		let sound = placed.is_ok() && sums_to(&dest, file.sha256).await;
		if !sound {
			let _ = std::fs::remove_file(&dest);
		}
	}
}

/// `<org>/<name>` of a file's Hugging Face repository, from where it is fetched. The engine keeps
/// a repository in a directory named for it, with `--` where the slash was.
fn repo_of(url: &str) -> Option<&str> {
	let rest = url.strip_prefix("https://huggingface.co/")?;
	let (repo, _) = rest.split_once("/resolve/")?;
	Some(repo)
}

/// Whether the file at `path` hashes to `sha256`.
async fn sums_to(path: &Path, sha256: &str) -> bool {
	let Ok(mut file) = tokio::fs::File::open(path).await else {
		return false;
	};
	let mut context = Context::new(&SHA256);
	let mut block = vec![0; 1024 * 1024];
	loop {
		let read = match file.read(&mut block).await {
			Ok(read) => read,
			Err(_) => return false,
		};
		if read == 0 {
			break;
		}
		context.update(&block[..read]);
	}
	hex(context.finish().as_ref()) == sha256
}

fn hex(bytes: &[u8]) -> String {
	bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Take the model off this machine: its directory and everything in it.
pub(crate) fn remove_in(dir: &Path) -> Result<(), String> {
	match std::fs::remove_dir_all(dir) {
		Ok(()) => Ok(()),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
		Err(e) => Err(format!("could not remove {}: {e}", dir.display())),
	}
}

/// The model off this machine.
pub(crate) fn remove(model: &Model) -> Result<(), String> {
	let dir = dir(model).ok_or_else(no_home)?;
	remove_in(&dir)
}

/// A size as a person reads it: megabytes under a gigabyte, and gigabytes from one up.
pub(crate) fn size(bytes: u64) -> String {
	if bytes < 1_000_000_000 {
		format!("{} MB", (bytes + 500_000) / 1_000_000)
	} else {
		format!("{:.1} GB", bytes as f64 / 1_000_000_000.0)
	}
}

/// The download going on at the moment, for whoever draws it.
static DOWNLOADING: Mutex<Option<Progress>> = Mutex::new(None);

fn slot() -> std::sync::MutexGuard<'static, Option<Progress>> {
	DOWNLOADING
		.lock()
		.unwrap_or_else(|error| error.into_inner())
}

/// Keep how far the download has got where [`downloading`] reads it.
fn remember(progress: Progress) {
	*slot() = Some(progress);
}

/// How far the download going on has got, if one is.
pub(crate) fn downloading() -> Option<Progress> {
	slot().as_ref().copied()
}

/// The model put on this machine with how far the download has got kept where [`downloading`]
/// reads it, and how it ended put in a line.
async fn with_slot(
	model: &'static Model,
	install: impl Future<Output = Result<(), String>>,
) -> Result<String, String> {
	let told = install.await;
	*slot() = None;
	told.map(|()| {
		let files = model.files.len();
		format!(
			"{} is here: {} in {} {}",
			model.title,
			size(model.bytes()),
			files,
			if files == 1 { "file" } else { "files" }
		)
	})
}

/// The model put on this machine as a job of its own, for `/models install`: the line says how
/// it ended. Which tools the model on this machine is offered is read again afterwards.
pub(crate) fn fetch(
	model: &'static Model,
) -> impl Future<Output = Result<String, String>> + Send + 'static {
	async move {
		let told = with_slot(model, install(model, remember)).await;
		refresh();
		told
	}
}

/// The name of the file a model's choice is kept in.
const STATE: &str = "models.toml";

/// The file a model's choice is kept in, under the user's data directory.
pub(crate) fn state_in(data: &Path) -> PathBuf {
	data.join(STATE)
}

/// Which models were chosen for this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Choice {
	/// The shape of the file, for when it changes.
	version: u32,
	/// The models chosen to be on this machine, in the order they were chosen.
	wanted: Vec<String>,
}

impl Default for Choice {
	fn default() -> Self {
		Self {
			version: 1,
			wanted: Vec::new(),
		}
	}
}

impl Choice {
	/// What the file at `path` says. Where there is none, or it cannot be read, nothing has been
	/// chosen.
	pub fn read(path: &Path) -> Self {
		std::fs::read_to_string(path)
			.ok()
			.and_then(|text| toml::from_str(&text).ok())
			.unwrap_or_default()
	}

	/// Kept at `path`, with its directory.
	pub fn write(&self, path: &Path) -> Result<(), String> {
		let parent = path
			.parent()
			.ok_or_else(|| format!("{} has no directory to live in", path.display()))?;
		std::fs::create_dir_all(parent)
			.map_err(|e| format!("could not create {}: {e}", parent.display()))?;
		let text = toml::to_string_pretty(&self).map_err(|e| e.to_string())?;
		// Written beside the file and moved into place, so a file that is there is never left half
		// written.
		let beside = path.with_extension("toml.new");
		std::fs::write(&beside, text)
			.map_err(|e| format!("could not write {}: {e}", beside.display()))?;
		std::fs::rename(&beside, path)
			.map_err(|e| format!("could not write {}: {e}", path.display()))
	}

	/// Whether the model was chosen to be on this machine.
	pub fn wants(&self, model: &Model) -> bool {
		self.wanted.iter().any(|id| id == model.id)
	}

	/// Choose the model, or unchoose it.
	pub fn choose(&mut self, model: &Model, wanted: bool) {
		self.wanted.retain(|id| id != model.id);
		if wanted {
			self.wanted.push(model.id.to_string());
		}
	}
}

/// The file the choice is kept in on this machine, for a user who has a home.
pub(crate) fn state_path() -> Option<PathBuf> {
	crate::loop_v1::dotenv::user_data_dir().map(|data| state_in(&data))
}

/// What has been chosen on this machine, where nothing has been if the file says nothing.
pub(crate) fn choice() -> Choice {
	state_path().map_or_else(Choice::default, |path| Choice::read(&path))
}

/// Keep the choice on this machine.
pub(crate) fn keep(choice: &Choice) -> Result<(), String> {
	let path = state_path().ok_or_else(no_home)?;
	choice.write(&path)
}

/// Choose the model to be on this machine, or not to be, and keep the choice.
pub(crate) fn want(model: &Model, wanted: bool) -> Result<(), String> {
	let mut choice = choice();
	choice.choose(model, wanted);
	keep(&choice)
}

/// Whether the vision model is on this machine. Read at the start of a session and whenever a
/// model is put on or taken off, so that the tools are not looked over for each request.
static VISION_HERE: AtomicBool = AtomicBool::new(false);

/// Read which models are on this machine. Called as a session starts, and after one is put on or
/// taken off.
pub(crate) fn refresh() {
	VISION_HERE.store(installed(by(Kind::Vision)), Ordering::Relaxed);
}

/// Whether a picture can be read on this machine.
pub(crate) fn vision_here() -> bool {
	VISION_HERE.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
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
				assert!(file.at.chars().all(|c| c.is_ascii()), "{}", file.at);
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

	#[test]
	fn the_vision_model_is_here_only_once_it_has_been_read() {
		// The tests run on whatever machine they run on, and none has put a model on it here.
		VISION_HERE.store(false, Ordering::Relaxed);
		assert!(!vision_here());
		VISION_HERE.store(true, Ordering::Relaxed);
		assert!(vision_here());
		VISION_HERE.store(false, Ordering::Relaxed);
	}
}
