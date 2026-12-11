//! The models this machine can run, and which of them are here.
//!
//! Three, each a set of files pinned to what its release says of them, how long each one is and
//! what it hashes to. A download is kept only when it is the file it says it is, and one that was
//! cut short is gone on with:
//!
//! - `lfm2.5-1.2b-instruct`, the chat model: what answers when there is no API key, served by
//!   mistral.rs ([`crate::local`]).
//! - `lfm2.5-vl-450m`, the vision model: what reads a picture for the chat model
//!   ([`crate::vision`]).
//! - `sd-turbo`, what `image_gen` draws with ([`crate::image`]).
//!
//! Which ones were chosen is kept in a small file, so that the question is asked on the first run
//! and not again, and a model that was chosen and is not here yet is fetched without asking.

use std::{
	path::{Path, PathBuf},
	sync::{
		Mutex,
		atomic::{AtomicBool, Ordering},
	},
};

use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use crate::image::fetch::{self, Pinned};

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

/// Stability's SD-Turbo, at the one commit its checksums are of, where its engine looks for the
/// three files it is made of (the diffusers layout). It has a licence of its own, free to use for
/// research and most other ends; for commercial use, see <https://stability.ai/license>.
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
	match MODELS.iter().find(|model| model.kind == kind) {
		Some(model) => model,
		None => refinery_base::invariant(
			"the model table has no entry for one of the kinds it lists",
		),
	}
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

/// The model on this machine, in its place under the cache. Which models are here is read again
/// afterwards: the tools the model is offered follow it.
pub(crate) async fn install(
	model: &'static Model,
	tell: impl FnMut(Progress) + Send,
) -> Result<(), String> {
	let cache = cache_dir().ok_or_else(no_home)?;
	let installed = install_in(&dir_in(&cache, model), model, &cache.join("hf"), &mut {
		tell
	})
	.await;
	refresh();
	installed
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
	remove_in(&dir)?;
	// Which models are on this machine is read again: the tools follow it.
	refresh();
	Ok(())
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
pub(crate) async fn fetch(model: &'static Model) -> Result<String, String> {
	let told = with_slot(model, install(model, remember)).await;
	refresh();
	told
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
	crate::dotenv::user_data_dir().map(|data| state_in(&data))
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
mod tests;
