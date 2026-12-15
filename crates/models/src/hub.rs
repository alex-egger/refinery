//! What the Hugging Face Hub offers for this engine: the publishers the search asks, the
//! repositories that come back, and the one file of a repository a model is.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use refinery_base::Error;
use refinery_base::error::Context as _;

/// How long a request to the Hub has to connect.
const CONNECT: Duration = Duration::from_secs(10);
/// How long a request to the Hub has to finish.
const WHOLE: Duration = Duration::from_secs(20);

/// The variable that points a new [`Hub`] somewhere else. It is honoured only where it names
/// this machine's own loopback, as [`endpoint_of`] reads it.
const ENV_ENDPOINT: &str = "REFINERY_HUB_ENDPOINT";

pub const ENDPOINT: &str = "https://huggingface.co";

/// How many models one search offers at most.
pub const MOST: usize = 12;

/// The organisations whose repositories the search offers. One constant: widening it is a change
/// here.
pub const PUBLISHERS: &[&str] = &[
	"LiquidAI",
	"Qwen",
	"unsloth",
	"bartowski",
	"ggml-org",
	"lmstudio-community",
	"mistralai",
	"google",
];

/// What the name of a repository can say it is, and so that it is no chat model, whatever chat
/// template its tokenizer carries: an embedding or a reranker answers with vectors and scores, a
/// base model was never taught to answer, and a model made for pictures is not the one that
/// answers here. A word of the name, apart from its neighbours.
pub const NOT_FOR_CHATTING: &[&str] = &[
	"base",
	"embedding",
	"embeddings",
	"rerank",
	"reranker",
	"vl",
	"vision",
];

/// The GGUF architectures the pinned engine (mistral.rs 0.9.5) loads, as the Hub spells them,
/// read out of that engine binary's own table on 2026-12-15. The check that follows an install
/// ([`crate::local::check`]) is what settles whether a model really loads; this list only keeps
/// the search from offering what that table has no row for. (`mistral3` appeared in the binary
/// too, but not in that table, so it is left out here.)
pub const ARCHITECTURES: &[&str] = &[
	"llama",
	"mistral",
	"mixtral",
	"phi2",
	"phi3",
	"phi4",
	"qwen2",
	"qwen3",
	"qwen3moe",
	"qwen3next",
	"gemma",
	"gemma2",
	"gemma3",
	"gemma3n",
	"gemma4",
	"starcoder2",
	"deepseek2",
	"glm4",
	"glm4moe",
	"glm4moelite",
	"smollm3",
	"gptoss",
	"lfm2",
	"lfm2moe",
];

/// Which of [`ARCHITECTURES`] are mixture-of-experts models: they answer at the pace of their
/// active parameters, not all of them.
pub const MOE: &[&str] = &[
	"qwen3moe",
	"qwen3next",
	"mixtral",
	"deepseek2",
	"glm4moe",
	"glm4moelite",
	"lfm2moe",
	"gptoss",
];

/// How many of what the publishers offered are looked at, most downloaded first. The detail
/// answers are what say whether a repository is offered at all, and one per repository is
/// already a fair number of requests to spend on a search.
const LOOKED_AT: usize = 24;

/// One file a repository publishes: its name in the repository, how long it is, and what it
/// hashes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quant {
	pub file: String,
	pub bytes: u64,
	pub sha256: String,
}

/// One repository the search offers, or one asked for by name: what it is and what its files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
	/// `<org>/<name>`, as the Hub names it.
	pub repo: String,
	/// The organisation that publishes it.
	pub publisher: String,
	/// The repository's name, after the slash.
	pub title: String,
	/// The commit its files are read at.
	pub revision: String,
	pub downloads: u64,
	/// What its model card says it is under, where it says.
	pub license: Option<String>,
	/// Its architecture, as the GGUF file spells it.
	pub architecture: String,
	/// All of its parameters.
	pub parameters: u64,
	/// `None` for a dense model. `Some(None)` for a mixture-of-experts model whose active count
	/// the name does not tell.
	pub moe: Option<Option<u64>>,
	pub context_length: u64,
	/// Its GGUF files, smallest first, each with its sha256.
	pub quants: Vec<Quant>,
}

impl Hit {
	/// Whether it is a mixture-of-experts model.
	pub fn is_moe(&self) -> bool {
		self.moe.is_some()
	}

	/// The parameters it computes with per token: all of them for a dense model, the name's
	/// count for a mixture-of-experts model whose name tells it, and none where the name does
	/// not.
	pub fn active(&self) -> Option<u64> {
		match self.moe {
			None => Some(self.parameters),
			Some(active) => active,
		}
	}

	/// The quant to fetch by default: `Q4_K_M` where the repository has one, otherwise the file
	/// nearest to 60% of the largest — large enough to be worth its space, small enough to be
	/// had.
	pub fn default_quant(&self) -> Option<&Quant> {
		if let Some(named) = self
			.quants
			.iter()
			.find(|quant| quant_name_of(model_name_of(&self.title), &quant.file) == "Q4_K_M")
		{
			return Some(named);
		}
		let largest = self.quants.last()?;
		let target = largest.bytes as f64 * 0.6;
		// Of two that are as near, the smaller file: `quants` is smallest first, and `min_by`
		// keeps the first of an equal pair.
		self.quants
			.iter()
			.min_by(|a, b| distance(a, target).total_cmp(&distance(b, target)))
	}

	/// The quant named `file` in this repository.
	pub fn quant(&self, file: &str) -> Option<&Quant> {
		self.quants.iter().find(|quant| quant.file == file)
	}

	/// Where `quant` of this repository is fetched from: a space in a name as `%20`, as a URL
	/// writes it.
	pub fn file_url(&self, endpoint: &str, quant: &Quant) -> String {
		format!(
			"{endpoint}/{}/resolve/{}/{}",
			self.repo,
			self.revision,
			quant.file.replace(' ', "%20")
		)
	}

	/// How it reads on one row of a list, on `machine`: the size of the file Enter would fetch,
	/// its parameters, how it sits in the memory, the pace it answers at, who publishes it, and
	/// how many downloaded it. The fit and the pace are estimates ([`crate::machine`]).
	pub fn note(&self, machine: crate::machine::Machine) -> String {
		// The file Enter would fetch is the one the row is about.
		let bytes = self.default_quant().map_or(0, |quant| quant.bytes);
		let mut parts = vec![self.default_quant().map_or_else(
			|| "no file".to_string(),
			|quant| crate::models::size(quant.bytes),
		)];
		parts.push(match self.moe {
			Some(Some(active)) => format!(
				"{} in {} active",
				crate::models::parameters_line(self.parameters),
				crate::models::parameters_line(active)
			),
			Some(None) => format!(
				"{}, mixture of experts",
				crate::models::parameters_line(self.parameters)
			),
			None => crate::models::parameters_line(self.parameters),
		});
		parts.push(self.stands(bytes, machine));
		parts.push(self.publisher.clone());
		parts.push(format!("{} downloads", count(self.downloads)));
		parts.join(" · ")
	}

	/// One row of the quantisations: the quant this file is, its size, and how it stands on
	/// `machine`, as a fit and a pace.
	pub fn quant_note(&self, quant: &Quant, machine: crate::machine::Machine) -> String {
		[
			quant_name_of(model_name_of(&self.title), &quant.file),
			crate::models::size(quant.bytes),
			self.stands(quant.bytes, machine),
		]
		.join(" · ")
	}

	/// What the model is called once it is picked: the model's name and, in brackets, the quant,
	/// where the file is named for the model; the file's name otherwise.
	pub fn picked_title(&self, quant: &Quant) -> String {
		let model_name = model_name_of(&self.title);
		let stem = quant.file.strip_suffix(".gguf").unwrap_or(&quant.file);
		let quant_name = stem
			.strip_prefix(model_name)
			.map(|after| after.strip_prefix('-').unwrap_or(after))
			.filter(|quant_name| !quant_name.is_empty() && *quant_name != stem);
		match quant_name {
			Some(quant_name) => format!("{model_name} ({quant_name})"),
			None => stem.to_string(),
		}
	}

	/// The confirmation's lines for `quant`: who publishes the model and under what licence,
	/// what the file is pinned to, and what it asks of `machine`.
	pub fn confirm(&self, quant: &Quant, machine: crate::machine::Machine) -> Vec<String> {
		vec![
			format!(
				"{} · {} · {} downloads",
				self.publisher,
				self.license.as_deref().unwrap_or("no licence named"),
				count(self.downloads)
			),
			format!(
				"pinned to commit {} and to sha256 {}",
				short(&self.revision),
				short(&quant.sha256)
			),
			format!(
				"{} · about {} of memory · {}",
				crate::models::size(quant.bytes),
				crate::models::size(crate::machine::needs(quant.bytes)),
				crate::machine::fit(quant.bytes, machine).word()
			),
		]
	}

	/// How a file of `bytes` of this model stands on `machine`: its fit and its pace.
	fn stands(&self, bytes: u64, machine: crate::machine::Machine) -> String {
		format!(
			"{} · {}",
			crate::machine::fit(bytes, machine).word(),
			crate::machine::pace(self.active()).word()
		)
	}
}

/// A download count as a person reads it: `1.2M`, `608.6K`, `1,234`.
fn count(downloads: u64) -> String {
	if downloads >= 1_000_000 {
		format!("{:.1}M", downloads as f64 / 1e6)
	} else if downloads >= 1_000 {
		format!("{:.1}K", downloads as f64 / 1e3)
	} else {
		format!("{downloads}")
	}
}

/// The first twelve characters of a hash, as a screen shows it.
fn short(hash: &str) -> &str {
	&hash[..hash.len().min(12)]
}

/// How far a quant is from `target`, in bytes.
fn distance(quant: &Quant, target: f64) -> f64 {
	(quant.bytes as f64 - target).abs()
}

/// A repository's name as its files spell it: without the `-GGUF` the repository's name ends in.
pub(crate) fn model_name_of(title: &str) -> &str {
	title.strip_suffix("-GGUF").unwrap_or(title)
}

/// The quant a file name carries: what it has after the model's own name, without its leading
/// `-`, or the whole name where the file is not named for the model.
pub(crate) fn quant_name_of(model_name: &str, file: &str) -> String {
	let stem = file.strip_suffix(".gguf").unwrap_or(file);
	if let Some(after) = stem.strip_prefix(model_name) {
		let after = after.strip_prefix('-').unwrap_or(after);
		if !after.is_empty() {
			return after.to_string();
		}
	}
	stem.to_string()
}

/// A client of the Hugging Face Hub, pointed at one endpoint.
pub struct Hub {
	endpoint: String,
	client: reqwest::Client,
}

impl Hub {
	/// A client of the public Hub, pointed at this machine's own loopback where the process
	/// environment (`REFINERY_HUB_ENDPOINT`) says so: a test on this machine points the client at
	/// its own stand-in that way. The value is taken only where it is a loopback address of this
	/// machine ([`endpoint_of`]), so a search or a download can never be sent anywhere but this
	/// machine or the Hub, whatever the environment says.
	pub fn new() -> Result<Self, Error> {
		Self::at(endpoint())
	}

	/// The same client, pointed wherever `endpoint` says. The stand-in servers of the tests come
	/// in through this one.
	pub fn at(endpoint: impl Into<String>) -> Result<Self, Error> {
		refinery_base::install_tls_provider();
		let client = reqwest::Client::builder()
			.connect_timeout(CONNECT)
			.timeout(WHOLE)
			.build()
			.context("HTTP client setup failed")?;
		Ok(Self {
			endpoint: endpoint.into(),
			client,
		})
	}

	/// What the publishers offer for `words`: one listing call per publisher in parallel, the
	/// most downloaded [`LOOKED_AT`] of them looked at in parallel, and at most [`MOST`]
	/// offered, mixture-of-experts models first, then by downloads. A repository that is not for
	/// this engine is dropped without a word; only where no listing answers at all is there an
	/// error.
	pub fn search(
		&self,
		words: &str,
	) -> refinery_base::BoxedFuture<'_, Result<Vec<Hit>, Error>> {
		// The words are owned, so the future borrows the client alone: a caller may hold it
		// under a shorter lifetime than the words.
		std::boxed::Box::pin(self.search_chain(words.to_string()))
	}

	async fn search_chain(&self, words: String) -> Result<Vec<Hit>, Error> {
		let words = words.as_str();
		// The Hub has no search over several authors, so one listing call goes to each
		// publisher, all of them at once.
		let listings = futures::future::join_all(
			PUBLISHERS
				.iter()
				.map(|publisher| self.listing(publisher, words)),
		)
		.await;
		let mut candidates: Vec<(u64, String)> = Vec::new();
		let mut first_error = None;
		for listed in listings {
			match listed {
				Ok(listed) => candidates.extend(listed),
				Err(error) => {
					first_error.get_or_insert(error);
				}
			}
		}
		if candidates.is_empty() {
			return match first_error {
				Some(error) => Err(error),
				None => Ok(Vec::new()),
			};
		}
		candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
		candidates.truncate(LOOKED_AT);
		let details =
			futures::future::join_all(candidates.iter().map(|(_, repo)| async move {
				self.detail(repo)
					.await
					.and_then(|detail| hit_of(&detail).map_err(Error::from))
			}))
			.await;
		// A detail call that did not answer, or answered with a repository that fails a
		// condition, is dropped without a word: only where no listing answers at all is there
		// an error.
		let mut hits: Vec<Hit> = details.into_iter().filter_map(Result::ok).collect();
		// Mixture-of-experts models answer at the pace of far fewer parameters, so they come
		// first; then the ones people use are the ones people have.
		hits.sort_by(|a, b| {
			b.is_moe()
				.cmp(&a.is_moe())
				.then_with(|| b.downloads.cmp(&a.downloads))
		});
		hits.truncate(MOST);
		Ok(hits)
	}

	/// What one publisher offers for `words`, most downloaded first: how many downloaded each
	/// one, and its name.
	async fn listing(
		&self,
		publisher: &str,
		words: &str,
	) -> Result<Vec<(u64, String)>, Error> {
		let mut query = vec![
			("author", publisher.to_string()),
			("filter", "gguf".to_string()),
			("sort", "downloads".to_string()),
			("direction", "-1".to_string()),
			("limit", LOOKED_AT.to_string()),
		];
		// The Hub takes no words where there are none to give it.
		if !words.is_empty() {
			query.push(("search", words.to_string()));
		}
		let listed: Vec<Listing> = self
			.client
			.get(format!("{}/api/models", self.endpoint))
			.query(&query)
			.send()
			.await
			.and_then(|response| response.error_for_status())
			.context(format!(
				"could not ask the Hugging Face Hub what {publisher} offers"
			))?
			.json()
			.await
			.context(format!(
				"the Hugging Face Hub did not answer for {publisher} in the shape the search \
				 reads"
			))?;
		Ok(listed
			.into_iter()
			.map(|listing| (listing.downloads, listing.id))
			.collect())
	}

	/// What the Hub says of one repository, as it says it.
	async fn detail(&self, repo: &str) -> Result<Value, Error> {
		self.client
			.get(format!("{}/api/models/{repo}", self.endpoint))
			.query(&[("blobs", "true")])
			.send()
			.await
			.and_then(|response| response.error_for_status())
			.context(format!("could not ask the Hugging Face Hub about {repo}"))?
			.json()
			.await
			.context(format!(
				"the Hugging Face Hub did not answer about {repo} in the shape the search reads"
			))
	}

	/// One repository, for `/models install <org>/<name>`: the same detail call and the same
	/// conditions [`search`] offers under, with a sentence saying which condition it failed.
	pub fn repository(
		&self,
		repo: &str,
	) -> refinery_base::BoxedFuture<'_, Result<Hit, Error>> {
		// The name is owned, as the words of `search` are: the future borrows the client alone.
		std::boxed::Box::pin(self.repository_chain(repo.to_string()))
	}

	async fn repository_chain(&self, repo: String) -> Result<Hit, Error> {
		let detail = self.detail(&repo).await?;
		hit_of(&detail).map_err(|refused| format!("{repo} is not offered: {refused}").into())
	}
}

/// The endpoint every request of this process goes to: the loopback stand-in the process
/// environment names, where it names one, and the public Hub otherwise. A picked model's file is
/// fetched from the same place its search came from, so a check on this machine is answered by
/// its stand-in from the first listing to the file.
pub(crate) fn endpoint() -> String {
	endpoint_of(std::env::var(ENV_ENDPOINT).ok().as_deref())
}

/// The endpoint for a value of [`ENV_ENDPOINT`]: the public Hub where the value is absent, and
/// where it is not a loopback address of this machine.
fn endpoint_of(value: Option<&str>) -> String {
	value
		.filter(|value| is_loopback_endpoint(value))
		.map_or_else(|| ENDPOINT.to_string(), ToString::to_string)
}

/// Whether `value` is `http://127.0.0.1:<port>` or `http://[::1]:<port>`, digits only in the
/// port and nothing after it: an address of this machine and no other.
fn is_loopback_endpoint(value: &str) -> bool {
	let port = match value
		.strip_prefix("http://127.0.0.1:")
		.or_else(|| value.strip_prefix("http://[::1]:"))
	{
		Some(port) => port,
		None => return false,
	};
	!port.is_empty()
		&& port.chars().all(|digit| digit.is_ascii_digit())
		&& port.parse::<u16>().is_ok()
}

/// What a search listing says of one repository: its name, and how many downloaded it. Anything
/// else the listing carries is none of the search's business.
#[derive(Debug, Deserialize)]
struct Listing {
	id: String,
	#[serde(default)]
	downloads: u64,
}

/// The repository a detail answer describes, where it is one this engine would load and the
/// search would offer. The error says which condition it failed, so a repository asked for by
/// name is refused with a reason.
fn hit_of(json: &Value) -> Result<Hit, String> {
	let repo = text(json.get("id")).ok_or("it is not named")?;
	let (publisher, title) = repo
		.split_once('/')
		.ok_or("its name has no organisation in it")?;
	if !PUBLISHERS.contains(&publisher) {
		return Err(format!("{publisher} is not a publisher the search offers"));
	}
	// Read before anything of the detail, for the template says too little: the tokenizer of an
	// embedding model carries the chat template of the family it came from.
	let said = title
		.split(|c: char| !c.is_ascii_alphanumeric())
		.map(|word| word.to_lowercase())
		.find(|word| NOT_FOR_CHATTING.contains(&word.as_str()));
	if let Some(word) = said {
		return Err(format!("its name says {word}, and it is not a chat model"));
	}
	let gated = match json.get("gated") {
		Some(Value::Bool(true)) => true,
		Some(Value::String(word)) => word != "false",
		_ => false,
	};
	if gated {
		return Err("it is gated: answering it asks for a key of one's own".to_string());
	}
	let Some(gguf) = json.get("gguf").and_then(Value::as_object) else {
		return Err(
			"it carries no GGUF details, so there is no file of it to pin".to_string(),
		);
	};
	let template = text(gguf.get("chat_template")).unwrap_or_default();
	if template.trim().is_empty() {
		return Err("it carries no chat template, so it cannot be talked to".to_string());
	}
	let architecture = text(gguf.get("architecture")).unwrap_or_default();
	if !ARCHITECTURES.contains(&architecture.as_str()) {
		return Err(format!(
			"its architecture {architecture} is not one the pinned engine loads"
		));
	}
	let parameters = number(gguf.get("total"))
		.ok_or("its parameter count is missing from its GGUF details".to_string())?;
	let mut quants: Vec<Quant> = json
		.get("siblings")
		.and_then(Value::as_array)
		.map(|siblings| {
			siblings
				.iter()
				.filter_map(|sibling| quant_of(sibling, model_name_of(title)))
				.collect()
		})
		.unwrap_or_default();
	quants.sort_by_key(|quant| quant.bytes);
	if quants.is_empty() {
		return Err(
			"no GGUF file in it is a chat model with a size and a checksum, so none can \
		            be fetched pinned"
				.to_string(),
		);
	}
	let moe = MOE
		.contains(&architecture.as_str())
		.then(|| active_of(title));
	Ok(Hit {
		repo: repo.clone(),
		publisher: publisher.to_string(),
		title: title.to_string(),
		revision: text(json.get("sha")).unwrap_or_default(),
		downloads: number(json.get("downloads")).unwrap_or(0),
		license: json
			.get("cardData")
			.and_then(|card| text(card.get("license"))),
		architecture,
		parameters,
		moe,
		context_length: number(gguf.get("context_length")).unwrap_or(0),
		quants,
	})
}

/// The GGUF file a sibling of a detail answer describes, where it is a chat model's file the
/// engine could be given: not a vision projector (`*-mmproj.gguf`), not one shard of a model
/// split across files, not a quantisation the engine cannot read ([`loadable`]), and with a size
/// and the checksum its storage reports.
fn quant_of(sibling: &Value, model_name: &str) -> Option<Quant> {
	let file = text(sibling.get("rfilename"))?;
	if !file.ends_with(".gguf") || file.contains("mmproj") {
		return None;
	}
	let tag = quant_name_of(model_name, &file);
	if is_shard(&tag) || !loadable(&tag) {
		return None;
	}
	let bytes = number(sibling.get("size"))?;
	let sha256 = lfs_sha256(sibling.get("lfs")?)?;
	if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
		return None;
	}
	Some(Quant {
		file,
		bytes,
		sha256,
	})
}

/// Whether a file is one shard of a model split across files, as the Hub names them:
/// `…-00001-of-00002.gguf`. One shard is no model, and the engine is given one file.
fn is_shard(tag: &str) -> bool {
	let Some((_, count)) = tag.rsplit_once("-of-") else {
		return false;
	};
	count.len() == 5 && count.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether a quantisation's tag names one the engine reads straight from a file. It loads F32,
/// F16, BF16, Q4_0, Q4_1, Q5_0, Q5_1, Q8_0, Q8_1 and the K-quants, and nothing else: not the
/// importance-matrix types (`IQ…`), the ternary ones (`TQ…`), the repacked `Q4_0_4_4` family, or
/// MXFP4, as it said on 2026-12-15. A file of the `Q2_K` or `Q3_K` family is left out as well:
/// the recipes the quantisers use put importance-matrix tensors in them, IQ4_NL in `ffn_gate`,
/// as the engine said that day of bartowski's SmolLM2-135M-Instruct at Q2_K and at Q3_K_S, which
/// is what the check after an install caught. The other mixes a tag can hide (`Q4_K_L`,
/// unsloth's `UD-…`) have not all been read by the engine, so a name cannot tell the whole of
/// it, and that check stays what settles a file.
fn loadable(tag: &str) -> bool {
	let kind = tag.to_ascii_uppercase();
	let kind = kind.strip_prefix("UD-").unwrap_or(&kind);
	let repacked = matches!(kind, "Q4_0_4_4" | "Q4_0_4_8" | "Q4_0_8_8");
	!(kind.starts_with("IQ")
		|| kind.starts_with("TQ")
		|| kind.contains("MXFP4")
		|| kind.starts_with("Q2_K")
		|| kind.starts_with("Q3_K")
		|| repacked)
}

/// The sha256 a sibling's LFS entry reports, written under `oid` or under `sha256` as the answer
/// has it, with its `sha256:` prefix where it carries one.
fn lfs_sha256(lfs: &Value) -> Option<String> {
	let written = text(lfs.get("oid").or_else(|| lfs.get("sha256")))?;
	Some(
		written
			.strip_prefix("sha256:")
			.map_or_else(|| written.clone(), ToString::to_string),
	)
}

/// The active parameter count a repository's name tells: in Qwen's spelling (`-A3B`, `-A22B`,
/// with an optional decimal, whatever the case), or outright for the two `gpt-oss` models, whose
/// names do not spell it. The Hub gives no expert counts, so this is all there is to read.
fn active_of(name: &str) -> Option<u64> {
	let lowered = name.to_lowercase();
	for (marker, active) in [
		("gpt-oss-120b", 5_100_000_000),
		("gpt-oss-20b", 3_600_000_000),
	] {
		if lowered.contains(marker) {
			return Some(active);
		}
	}
	let mut rest = lowered.as_str();
	while let Some(at) = rest.find("-a") {
		rest = &rest[at + "-a".len()..];
		let spelled: String = rest
			.chars()
			.take_while(|digit| digit.is_ascii_digit() || *digit == '.')
			.collect();
		let after = rest.chars().nth(spelled.chars().count());
		if !spelled.is_empty()
			&& after == Some('b')
			&& let Ok(billions) = spelled.parse::<f64>()
		{
			return Some((billions * 1e9).round() as u64);
		}
	}
	None
}

/// The text of a JSON value, where it is one.
fn text(value: Option<&Value>) -> Option<String> {
	value.and_then(Value::as_str).map(ToString::to_string)
}

/// The count of a JSON value, where it is one: the Hub writes its numbers as numbers, and its
/// own tools are also seen to write them as strings, so both are read.
fn number(value: Option<&Value>) -> Option<u64> {
	let value = value?;
	if let Some(count) = value.as_u64() {
		return Some(count);
	}
	if let Some(count) = value.as_f64() {
		return Some(count as u64);
	}
	text(Some(value))?.parse::<u64>().ok()
}

#[cfg(test)]
mod tests;
