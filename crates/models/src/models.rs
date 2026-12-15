//! The models this machine can run, and which of them are here.
//!
//! The catalogue is compiled in, and it grows by what the user picks from Hugging Face
//! ([`crate::hub`]): the whole tree reads [`all`], the catalogue first and the picked after it.
//!
//! Six are compiled in, each a set of files pinned to what its release says of them, how long
//! each one is and what it hashes to. A download is kept only when it is the file it says it is,
//! and one that was cut short is gone on with:
//!
//! - four chat models, one of which answers when there is no API key, served by mistral.rs
//!   ([`crate::local`]): `lfm2.5-1.2b-instruct`, `qwen3-1.7b`, `llama-3.2-3b-instruct` and
//!   `qwen3-4b`. Which one answers is the user's to say, and is kept with the choice below.
//! - `lfm2.5-vl-450m`, the vision model: what reads a picture for the chat model
//!   (`vision`). It is fetched on the first picture read.
//! - `sd-turbo`, what `image_gen` draws with (`image`).
//!
//! Which ones were chosen is kept in a small file, so that the question is asked on the first run
//! and not again, and a model that was chosen and is not here yet is fetched without asking. The
//! models picked from Hugging Face are kept in the same file, pinned to the file, its commit, its
//! length and its sum, as they were when they were picked.

use std::{
	path::{Path, PathBuf},
	sync::{
		Mutex, OnceLock,
		atomic::{AtomicBool, Ordering},
	},
};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use crate::fetch::{self, Pinned};

pub(crate) use refinery_base::cache_dir;
use refinery_base::error::Context as _;
use refinery_base::{Digest, Error, Sha256};

/// What a model is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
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
pub struct File {
	pub at: &'static str,
	pub url: &'static str,
	pub bytes: u64,
	pub sha256: &'static str,
}

/// Where a model is from: the catalogue compiled in, or what the user picked from Hugging Face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
	/// One of the six the catalogue has.
	Catalog,
	/// One the user picked from Hugging Face, pinned when it was picked.
	HuggingFace,
}

/// A model this machine can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
	pub id: &'static str,
	pub kind: Kind,
	/// What it is called on screen.
	pub title: &'static str,
	/// What it is for, in a few words.
	pub blurb: &'static str,
	pub files: &'static [File],
	/// Where it is from: the catalogue, or the user's pick from Hugging Face.
	pub source: Source,
}

/// Liquid's chat model, as one file quantised to Q4_K_M, at the one commit its checksum is of.
/// It is under Liquid's own licence.
const CHAT_FILE: File = File {
	at: "LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
	url: "https://huggingface.co/LiquidAI/LFM2.5-1.2B-Instruct-GGUF/resolve/8ed288026e23958ad9dfa92d53ed773a8eee7125/LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
	bytes: 730_895_168,
	sha256: "b1b3de114215d9507409a662a501a631095a479a419584e8a2ded6304b19b4f5",
};

/// Qwen3-1.7B, as one file quantised to Q4_K_M, at the one commit its checksum is of. Apache-2.0.
const QWEN3_1_7B_FILE: File = File {
	at: "Qwen3-1.7B-Q4_K_M.gguf",
	url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/d7f544eead698dbd1f15126ef60b45a1e1933222/Qwen3-1.7B-Q4_K_M.gguf",
	bytes: 1_107_409_472,
	sha256: "b139949c5bd74937ad8ed8c8cf3d9ffb1e99c866c823204dc42c0d91fa181897",
};

/// Meta's Llama 3.2 3B Instruct, as one file quantised to Q4_K_M, at the one commit its checksum
/// is of. It is under the Llama 3.2 Community Licence, which is not an open-source licence: it
/// carries Meta's acceptable-use policy and asks that the model be attributed. See
/// <https://www.llama.com/llama3_2/license/>.
const LLAMA_3_2_3B_FILE: File = File {
	at: "Llama-3.2-3B-Instruct-Q4_K_M.gguf",
	url: "https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF/resolve/5ab33fa94d1d04e903623ae72c95d1696f09f9e8/Llama-3.2-3B-Instruct-Q4_K_M.gguf",
	bytes: 2_019_377_696,
	sha256: "6c1a2b41161032677be168d354123594c0e6e67d2b9227c84f296ad037c728ff",
};

/// Qwen3-4B, as one file quantised to Q4_K_M, at the one commit its checksum is of. Apache-2.0.
const QWEN3_4B_FILE: File = File {
	at: "Qwen3-4B-Q4_K_M.gguf",
	url: "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf",
	bytes: 2_497_280_256,
	sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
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

/// The catalogue proper: the models compiled in, in the order the first run offers them — the
/// chat models smallest first, then the one that reads pictures, then the one that draws them.
/// What the user picked from Hugging Face is beside it, in [`all`], never in here.
pub const MODELS: &[Model] = &[
	Model {
		id: "lfm2.5-1.2b-instruct",
		kind: Kind::Chat,
		title: "LFM2.5-1.2B-Instruct",
		blurb: "1.2B · answers with no key",
		files: &[CHAT_FILE],
		source: Source::Catalog,
	},
	Model {
		id: "qwen3-1.7b",
		kind: Kind::Chat,
		title: "Qwen3-1.7B",
		blurb: "1.7B · answers with no key",
		files: &[QWEN3_1_7B_FILE],
		source: Source::Catalog,
	},
	Model {
		id: "llama-3.2-3b-instruct",
		kind: Kind::Chat,
		title: "Llama-3.2-3B-Instruct",
		blurb: "3B · answers with no key",
		files: &[LLAMA_3_2_3B_FILE],
		source: Source::Catalog,
	},
	Model {
		id: "qwen3-4b",
		kind: Kind::Chat,
		title: "Qwen3-4B",
		blurb: "4B · answers with no key",
		files: &[QWEN3_4B_FILE],
		source: Source::Catalog,
	},
	Model {
		id: "lfm2.5-vl-450m",
		kind: Kind::Vision,
		title: "LFM2.5-VL-450M",
		blurb: "reads pictures",
		files: &VISION_FILES,
		source: Source::Catalog,
	},
	Model {
		id: "sd-turbo",
		kind: Kind::Draw,
		title: "SD-Turbo",
		blurb: "draws pictures",
		files: &DRAW_FILES,
		source: Source::Catalog,
	},
];

/// The model with this id, as `/models install <id>` names it: the catalogue's, or one the user
/// picked, as `<org>/<name>@<file>`.
pub fn find(id: &str) -> Option<&'static Model> {
	find_in(all(), id)
}

/// The model with this id in `table`, where there is one.
fn find_in(table: &'static [Model], id: &str) -> Option<&'static Model> {
	table.iter().find(|model| model.id == id)
}

/// The chat model with this id, where the catalog has one by that name.
pub fn find_chat(id: &str) -> Option<&'static Model> {
	find(id).filter(|model| model.kind == Kind::Chat)
}

/// The chat models, catalogue first and the picked after, the smallest of the catalogue first.
pub fn chats() -> impl Iterator<Item = &'static Model> + Clone {
	all().iter().filter(|model| model.kind == Kind::Chat)
}

/// The one model there is of a kind that has exactly one. The catalogue only: what is picked is
/// a chat model, and neither of these two is ever picked.
fn only_of(kind: Kind) -> &'static Model {
	let mut of = MODELS.iter().filter(|model| model.kind == kind);
	match (of.next(), of.next()) {
		(Some(model), None) => model,
		_ => refinery_base::invariant(
			"a kind of model that has exactly one does not have exactly one",
		),
	}
}

/// The model that reads a picture for the chat model.
pub fn vision() -> &'static Model {
	only_of(Kind::Vision)
}

/// The model `image_gen` draws with.
pub fn draw() -> &'static Model {
	only_of(Kind::Draw)
}

/// The chat model that answers where nothing was named and none is here: the first in the
/// table, which is the smallest of the catalogue.
pub fn first_chat() -> &'static Model {
	match chats().next() {
		Some(model) => model,
		None => refinery_base::invariant("the model table has no chat model"),
	}
}

/// The chat model that answers, from `choice` and what is `here`: the one that was named, where
/// it is a chat model of the table; otherwise the first chat model that is here; otherwise the
/// first in the table. A named model is the one that answers whether or not it is here yet: it
/// is fetched, and a start that finds it missing says so rather than answering with another.
pub(crate) fn answering_in(
	choice: &Choice,
	here: impl Fn(&'static Model) -> bool,
) -> &'static Model {
	choice
		.answering()
		.and_then(find_chat)
		.or_else(|| chats().find(|model| here(model)))
		.unwrap_or_else(first_chat)
}

/// The chat model that answers on this machine.
pub fn answering() -> &'static Model {
	answering_in(&choice(), installed)
}

impl Model {
	/// How many bytes the whole model is.
	pub fn bytes(&self) -> u64 {
		self.files.iter().map(|file| file.bytes).sum()
	}
}

/// A model the user picked from Hugging Face, pinned when it was picked: what the screen says of
/// it, and the one file of it, its commit, its length and its sum, as the Hub said they were.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
	/// `<org>/<name>@<file>`, as [`find`] names it and this file keeps it.
	pub id: String,
	/// What it is called on screen.
	pub title: String,
	/// What it is for, in a few words.
	pub blurb: String,
	/// `<org>/<name>`, as the Hub names the repository.
	pub repository: String,
	/// The commit its file is read at.
	pub revision: String,
	/// The file's name in its repository.
	pub file: String,
	pub bytes: u64,
	pub sha256: String,
	/// Its architecture, as the GGUF file spells it.
	pub architecture: String,
	/// All of its parameters.
	pub parameters: u64,
	/// The parameters it computes with per token, where the repository's name tells them.
	pub active: Option<u64>,
	pub context_length: u64,
}

/// A hit of the search and the one file of it the user chose, as a picked model: pinned where
/// the Hub pinned it, named and said for the screen.
pub fn hub_pick(hit: &crate::hub::Hit, quant: &crate::hub::Quant) -> Picked {
	let model_name = crate::hub::model_name_of(&hit.title);
	// The quant is what the file name has after the model's own name; where the file is not
	// named for the model, the file is what the screen calls it.
	let stem = quant.file.strip_suffix(".gguf").unwrap_or(&quant.file);
	let title = match stem
		.strip_prefix(model_name)
		.map(|after| after.strip_prefix('-').unwrap_or(after))
	{
		Some(quant_name) if !quant_name.is_empty() && quant_name != stem => {
			format!("{model_name} ({quant_name})")
		}
		_ => stem.to_string(),
	};
	let blurb = match hit.moe {
		// The parameters a mixture-of-experts model answers at are its active ones, not all of
		// it, and that is the count worth saying.
		Some(Some(active)) => format!(
			"{} in {} active · mixture of experts · from {}",
			parameters_line(hit.parameters),
			parameters_line(active),
			hit.publisher
		),
		Some(None) => format!(
			"{} · mixture of experts · from {}",
			parameters_line(hit.parameters),
			hit.publisher
		),
		None => format!(
			"{} · from {}",
			parameters_line(hit.parameters),
			hit.publisher
		),
	};
	Picked {
		id: format!("{}@{}", hit.repo, quant.file),
		title,
		blurb,
		repository: hit.repo.clone(),
		revision: hit.revision.clone(),
		file: quant.file.clone(),
		bytes: quant.bytes,
		sha256: quant.sha256.clone(),
		architecture: hit.architecture.clone(),
		parameters: hit.parameters,
		active: hit.active(),
		context_length: hit.context_length,
	}
}

/// A parameter count as a person reads it: `1.2B`, `3B`, `30B`, with one decimal under ten
/// billion and none from there up.
fn parameters_line(parameters: u64) -> String {
	let billions = parameters as f64 / 1e9;
	if billions >= 10.0 {
		format!("{}B", billions as u64)
	} else {
		let said = format!("{billions:.1}B");
		said.strip_suffix(".0B")
			.map_or(said.clone(), |without| format!("{without}B"))
	}
}

/// The whole table: the catalogue first, then what the user picked, in the file's order. The
/// table is read again when the file's picked change, and not before.
pub fn all() -> &'static [Model] {
	match (refinery_base::dotenv::user_data_dir(), cache_dir()) {
		(Some(data), Some(cache)) => all_in(&data, &cache),
		// Nowhere to read a choice from, so nothing was picked: the catalogue as it is.
		_ => MODELS,
	}
}

/// [`all`], read from a data directory and a cache of the caller's: the shape the tests hand
/// their own directories in. The cache is not read here — the table's words do not depend on
/// where the files land — but it is an argument, as [`dir_in`] is.
pub(crate) fn all_in(data: &Path, _cache: &Path) -> &'static [Model] {
	// What the table was last built from, against what the file says now. The words of a model
	// are leaked into it, because the whole tree passes `&'static Model` about and a copy in a
	// lifetime of its own would be a second table for nothing; a few kilobytes per change of
	// the file are left behind on purpose.
	static BUILT: Mutex<Option<(Vec<Picked>, &'static [Model])>> = Mutex::new(None);
	let picked = Choice::read(&state_in(data)).picked;
	let mut built = BUILT.lock().unwrap_or_else(|error| error.into_inner());
	if let Some((was, table)) = built.as_ref()
		&& *was == picked
	{
		return table;
	}
	let mut table = MODELS.to_vec();
	table.extend(picked.iter().cloned().map(model_of));
	let table: &'static [Model] = Box::leak(table.into_boxed_slice());
	*built = Some((picked, table));
	table
}

/// The model a picked one is: its words leaked, as the catalogue's are.
fn model_of(picked: Picked) -> Model {
	let url = format!(
		"{}/{}/resolve/{}/{}",
		crate::hub::ENDPOINT,
		picked.repository,
		picked.revision,
		picked.file.replace(' ', "%20")
	);
	Model {
		id: picked.id.leak(),
		kind: Kind::Chat,
		title: picked.title.leak(),
		blurb: picked.blurb.leak(),
		source: Source::HuggingFace,
		files: Box::leak(
			vec![File {
				at: picked.file.leak(),
				url: url.leak(),
				bytes: picked.bytes,
				sha256: picked.sha256.leak(),
			}]
			.into_boxed_slice(),
		),
	}
}

/// What the user picked with this id, where they did.
pub fn picked(id: &str) -> Option<Picked> {
	state_path().and_then(|path| {
		Choice::read(&path)
			.picked
			.into_iter()
			.find(|picked| picked.id == id)
	})
}

/// Whether the model is one the user picked from Hugging Face, rather than one of the catalogue.
pub fn is_picked(model: &Model) -> bool {
	model.source == Source::HuggingFace
}

/// Record a model picked from Hugging Face, choose it to be on this machine, and give the model
/// as the tree reads it.
pub fn pick(picked: Picked) -> Result<&'static Model, Error> {
	let id = picked.id.clone();
	let mut choice = choice();
	choice.pick(picked);
	keep(&choice)?;
	// The table is read again with the picked model in it: [`keep`] changed the file, so [`all`]
	// builds afresh, and the model is in it.
	all();
	find(&id)
		.filter(|model| is_picked(model))
		.ok_or_else(|| format!("{id} was recorded, and did not stay in the table").into())
}

/// Take a model picked from Hugging Face back out of the choice: no longer picked, no longer
/// wanted on this machine, and no longer the one that answers where it named it.
pub fn unpick(id: &str) -> Result<(), Error> {
	let mut choice = choice();
	choice.unpick(id);
	keep(&choice)
}

/// The directory a model's files are kept in, under the cache. A picked model sits under
/// `picked/`, named for its repository, so it never collides with a catalogue one.
pub(crate) fn dir_in(cache: &Path, model: &Model) -> PathBuf {
	match model.kind {
		Kind::Draw => cache.join("image").join("models").join(model.id),
		_ if model.source == Source::HuggingFace => cache.join("models").join("picked").join(
			model
				.id
				.split_once('@')
				.map_or(model.id, |(repository, _)| repository)
				.replace('/', "--"),
		),
		_ => cache.join("models").join(model.id),
	}
}

/// The model's directory on this machine, for a user who has a home.
pub fn dir(model: &Model) -> Option<PathBuf> {
	cache_dir().map(|cache| dir_in(&cache, model))
}

fn no_home() -> String {
	"no home directory: the models live in ~/.cache/refinery".to_string()
}

/// The file of the chat model that answers, where the engine is pointed at it. It is one file.
pub fn chat_file() -> Result<PathBuf, Error> {
	file_of(answering())
		.ok_or_else(no_home)
		.map_err(Error::from)
}

/// The one file of a chat model on this machine.
pub(crate) fn file_of(model: &Model) -> Option<PathBuf> {
	dir(model).map(|dir| dir.join(model.files[0].at))
}

/// The vision model's directory, where the engine is pointed at it.
pub fn vision_dir() -> Result<PathBuf, Error> {
	dir(vision()).ok_or_else(no_home).map_err(Error::from)
}

/// Whether every file of the model is in `dir`, whole.
pub(crate) fn installed_in(dir: &Path, model: &Model) -> bool {
	model
		.files
		.iter()
		.all(|file| fetch::whole(&dir.join(file.at), file.bytes))
}

/// Whether the model is on this machine.
pub fn installed(model: &Model) -> bool {
	dir(model).is_some_and(|dir| installed_in(&dir, model))
}

/// How many bytes are left to fetch before the model is here.
pub fn outstanding_in(dir: &Path, model: &Model) -> u64 {
	model
		.files
		.iter()
		.filter(|file| !fetch::whole(&dir.join(file.at), file.bytes))
		.map(|file| file.bytes)
		.sum()
}

/// How far the download of one file of a model has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
	pub model: &'static Model,
	pub file: &'static File,
	/// The bytes down so far, of `total`.
	pub done: u64,
	pub total: u64,
}

/// Put `model` on this machine in `dir`. A file the engine fetched for an earlier version of
/// refinery sits in its cache under `hf`, and one the user's own Hugging Face tools fetched sits
/// in the standard cache at `hub`; either is put in place from there where it is the file. The
/// rest is fetched, and how far each one has got is told as it comes down.
pub(crate) async fn install_in(
	dir: &Path,
	model: &'static Model,
	hf: &Path,
	hub: Option<&Path>,
	tell: impl FnMut(Progress) + Send,
) -> Result<(), Error> {
	adopt(dir, model, hf).await;
	if let Some(hub) = hub {
		adopt_hub(dir, model, hub).await;
	}
	fetch_files_in(dir, model, model.files, &mut { tell }).await
}

/// The model on this machine, in its place under the cache. Which models are here is read again
/// afterwards: the tools the model is offered follow it.
pub fn install<'a>(
	model: &'static Model,
	tell: impl FnMut(Progress) + Send + 'a,
) -> refinery_base::BoxedFuture<'a, Result<(), Error>> {
	std::boxed::Box::pin(install_chain(model, std::boxed::Box::new(tell)))
}

/// `install`'s engine, told through a trait object so that it is compiled once, whatever closure
/// a caller passes.
async fn install_chain<'a>(
	model: &'static Model,
	tell: std::boxed::Box<dyn FnMut(Progress) + Send + 'a>,
) -> Result<(), Error> {
	let cache = cache_dir().ok_or_else(no_home)?;
	let hub = hub_cache();
	let installed = install_in(
		&dir_in(&cache, model),
		model,
		&cache.join("hf"),
		hub.as_deref(),
		&mut { tell },
	)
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
) -> Result<(), Error> {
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
		if fetch::whole(&blob, file.bytes) && place(&blob, &dest, file.sha256).await {
			continue;
		}
	}
}

/// The standard Hugging Face cache on this machine, where its own tools keep what they fetched:
/// `~/.cache/huggingface/hub`. Nowhere, for a user who has no home.
fn hub_cache() -> Option<PathBuf> {
	std::env::home_dir().map(|home| home.join(".cache").join("huggingface").join("hub"))
}

/// A file of `model` that the user's own Hugging Face tools fetched is in the standard cache at
/// `hub`, as `models--<org>--<name>/snapshots/<commit>/<file>`. Where a copy of it there is the
/// file's length and hashes to what it must, it is linked into place rather than fetched again;
/// anything else is left for the download.
async fn adopt_hub(dir: &Path, model: &Model, hub: &Path) {
	for file in model.files {
		let dest = dir.join(file.at);
		if fetch::whole(&dest, file.bytes) {
			continue;
		}
		let Some(repo) = repo_of(file.url) else {
			continue;
		};
		let snapshots = hub
			.join(format!("models--{}", repo.replace('/', "--")))
			.join("snapshots");
		let Ok(entries) = std::fs::read_dir(&snapshots) else {
			continue;
		};
		for entry in entries.flatten() {
			let snapshot = entry.path();
			if !snapshot.is_dir() {
				continue;
			}
			let file_there = snapshot.join(file.at);
			if fetch::whole(&file_there, file.bytes)
				&& place(&file_there, &dest, file.sha256).await
			{
				break;
			}
		}
	}
}

/// `source` linked into place at `dest`, copied where the cache is on another disk; true where
/// what landed at `dest` hashes to `sha256`, and swept away where it does not.
async fn place(source: &Path, dest: &Path, sha256: &str) -> bool {
	if let Some(parent) = dest.parent() {
		let _ = std::fs::create_dir_all(parent);
	}
	// Linked, so the two copies are one file; copied where the cache is on another disk.
	let placed =
		std::fs::hard_link(source, dest).or_else(|_| std::fs::copy(source, dest).map(|_| ()));
	let sound = placed.is_ok() && sums_to(dest, sha256).await;
	if !sound {
		let _ = std::fs::remove_file(dest);
	}
	sound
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
	let mut context = Sha256::new();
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
	hex(context.finalize().as_ref()) == sha256
}

fn hex(bytes: &[u8]) -> String {
	bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Take the model off this machine: its directory and everything in it.
pub(crate) fn remove_in(dir: &Path) -> Result<(), Error> {
	match std::fs::remove_dir_all(dir) {
		Ok(()) => Ok(()),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
		Err(e) => Err(format!("could not remove {}: {e}", dir.display()).into()),
	}
}

/// The model off this machine. A picked one is forgotten with its files: nothing asks after it
/// again.
pub fn remove(model: &Model) -> Result<(), Error> {
	let dir = dir(model).ok_or_else(no_home)?;
	remove_in(&dir)?;
	if is_picked(model) {
		unpick(model.id)?;
	}
	// Which models are on this machine is read again: the tools follow it.
	refresh();
	Ok(())
}

/// A size as a person reads it: megabytes under a gigabyte, and gigabytes from one up.
pub fn size(bytes: u64) -> String {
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
pub fn downloading() -> Option<Progress> {
	slot().as_ref().copied()
}

/// The model put on this machine with how far the download has got kept where [`downloading`]
/// reads it, and how it ended put in a line.
async fn with_slot(
	model: &'static Model,
	install: impl Future<Output = Result<(), Error>>,
) -> Result<String, Error> {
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
pub fn fetch(
	model: &'static Model,
) -> refinery_base::BoxedFuture<'static, Result<String, Error>> {
	std::boxed::Box::pin(fetch_chain(model))
}

async fn fetch_chain(model: &'static Model) -> Result<String, Error> {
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
pub struct Choice {
	/// The shape of the file, for when it changes.
	version: u32,
	/// The models chosen to be on this machine, in the order they were chosen.
	wanted: Vec<String>,
	/// The chat model that answers, where one was named. A file written before there was a
	/// choice to make says nothing of it, and reads as though none was.
	#[serde(skip_serializing_if = "Option::is_none")]
	answer: Option<String>,
	/// The models picked from Hugging Face, in the order they were picked. A file written before
	/// there was picking says nothing of them, and reads as though none was.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	picked: Vec<Picked>,
}

impl Default for Choice {
	fn default() -> Self {
		Self {
			version: 3,
			wanted: Vec::new(),
			answer: None,
			picked: Vec::new(),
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
	pub fn write(&self, path: &Path) -> Result<(), Error> {
		let parent = path
			.parent()
			.ok_or_else(|| format!("{} has no directory to live in", path.display()))?;
		std::fs::create_dir_all(parent)
			.context(format!("could not create {}", parent.display()))?;
		let text = toml::to_string_pretty(&self)?;
		// Written beside the file and moved into place, so a file that is there is never left half
		// written.
		let beside = path.with_extension("toml.new");
		std::fs::write(&beside, text)
			.context(format!("could not write {}", beside.display()))?;
		std::fs::rename(&beside, path).context(format!("could not write {}", path.display()))
	}

	/// Whether the model was chosen to be on this machine.
	pub fn wants(&self, model: &Model) -> bool {
		self.wanted.iter().any(|id| id == model.id)
	}

	/// Choose the model, or unchoose it. A chat model taken off this machine is no longer the
	/// one that answers.
	pub fn choose(&mut self, model: &Model, wanted: bool) {
		self.wanted.retain(|id| id != model.id);
		if wanted {
			self.wanted.push(model.id.to_string());
		} else if self.answer.as_deref() == Some(model.id) {
			self.answer = None;
		}
	}

	/// The id of the chat model that answers, where one was named.
	pub fn answering(&self) -> Option<&str> {
		self.answer.as_deref()
	}

	/// Name the chat model that answers, and choose it to be on this machine: a model that
	/// answers is one that is kept.
	pub fn answer_with(&mut self, model: &Model) {
		self.choose(model, true);
		self.answer = Some(model.id.to_string());
	}

	/// The model picked from Hugging Face is chosen in place of one with its id, and chosen to be
	/// on this machine.
	pub fn pick(&mut self, picked: Picked) {
		self.picked.retain(|kept| kept.id != picked.id);
		let id = picked.id.clone();
		self.picked.push(picked);
		self.wanted.retain(|kept| *kept != id);
		self.wanted.push(id);
	}

	/// The model picked from Hugging Face with this id is taken back out: no longer picked, no
	/// longer wanted on this machine, and no longer the one that answers where it named it.
	pub fn unpick(&mut self, id: &str) {
		self.picked.retain(|kept| kept.id != id);
		self.wanted.retain(|kept| kept != id);
		if self.answer.as_deref() == Some(id) {
			self.answer = None;
		}
	}
}

/// The file the choice is kept in on this machine, for a user who has a home.
pub(crate) fn state_path() -> Option<PathBuf> {
	refinery_base::dotenv::user_data_dir().map(|data| state_in(&data))
}

/// What has been chosen on this machine, where nothing has been if the file says nothing.
pub fn choice() -> Choice {
	state_path().map_or_else(Choice::default, |path| Choice::read(&path))
}

/// Keep the choice on this machine.
pub(crate) fn keep(choice: &Choice) -> Result<(), Error> {
	let path = state_path().ok_or_else(no_home)?;
	choice.write(&path)
}

/// Choose the model to be on this machine, or not to be, and keep the choice.
pub fn want(model: &Model, wanted: bool) -> Result<(), Error> {
	let mut choice = choice();
	choice.choose(model, wanted);
	keep(&choice)
}

/// Name the chat model that answers on this machine, and keep the choice.
pub fn answer_with(model: &Model) -> Result<(), Error> {
	let mut choice = choice();
	choice.answer_with(model);
	keep(&choice)
}

/// Whether the vision model is on this machine. Read at the start of a session and whenever a
/// model is put on or taken off, so that the tools are not looked over for each request.
static VISION_HERE: AtomicBool = AtomicBool::new(false);

/// Read which models are on this machine. Called as a session starts, and after one is put on or
/// taken off.
pub fn refresh() {
	VISION_HERE.store(installed(vision()), Ordering::Relaxed);
}

/// Whether a picture can be read on this machine.
pub fn vision_here() -> bool {
	VISION_HERE.load(Ordering::Relaxed)
}

/// The chat model this session's server was started with, so that it is not taken off under the
/// session.
static SERVING: OnceLock<&'static Model> = OnceLock::new();

/// Remember the chat model this session's server was started with.
pub fn serving(model: &'static Model) {
	let _ = SERVING.set(model);
}

/// The chat model this session's server was started with, where the session runs on this machine.
pub fn served() -> Option<&'static Model> {
	SERVING.get().copied()
}

/// The vision model put on this machine if it is not here yet: the first picture read fetches
/// it, the way the first picture drawn fetches what draws it. It is chosen before it is
/// fetched, so that a fetch cut short is tried again without asking. `saying` is given the
/// sentence for the screen as the download starts; nothing is fetched, and nothing said, where
/// the model is here already.
pub fn fetch_vision<'a>(
	saying: impl FnOnce(String) + Send + 'a,
) -> refinery_base::BoxedFuture<'a, Result<String, Error>> {
	std::boxed::Box::pin(fetch_vision_chain(std::boxed::Box::new(saying)))
}

/// `fetch_vision`'s engine, told through a trait object so that it is compiled once, whatever
/// closure a caller passes.
async fn fetch_vision_chain<'a>(
	saying: std::boxed::Box<dyn FnOnce(String) + Send + 'a>,
) -> Result<String, Error> {
	let model = vision();
	if installed(model) {
		return Ok(format!("{} is here already", model.title));
	}
	want(model, true)?;
	saying(format!(
		"fetching the vision model: {} ({}, once)",
		model.title,
		size(model.bytes())
	));
	fetch(model).await
}

#[cfg(test)]
mod tests;
