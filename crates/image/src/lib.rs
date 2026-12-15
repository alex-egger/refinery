#![forbid(unsafe_code)]

//! Drawing an image for the workspace: on this machine with SD-Turbo, or on the provider's
//! image model. Which of the two are on offer comes from the configuration.
//!
//! `local` fetches the engine and the model the first time an image is drawn, and says on
//! screen what it is fetching; `cloud` calls the provider's Images API with the session's key.
//! [`read`] says what is in a picture of the workspace, [`clipboard`] is a picture as the system
//! clipboard holds it, and [`vision`] is the small model on this machine that reads one.

pub mod clipboard;
pub(crate) mod cloud;
pub mod generate;
pub(crate) mod local;
pub mod read;
pub mod vision;
use refinery_base::Error;
pub(crate) use refinery_base::zip;

use std::{
	sync::{Mutex, RwLock},
	time::Instant,
};

use refinery_base::dotenv::{Env, Provider};

/// OpenAI's own address, for a key of its own that came with none.
const OPENAI_BASE: &str = "https://api.openai.com/v1";
/// The image model asked for when a provider has one and none is named.
pub(crate) const GPT_IMAGE: &str = "gpt-image-1";

/// What an image is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Engine {
	Local,
	Cloud,
}

impl Engine {
	/// `local` or `cloud`. Anything else means whichever is there.
	fn parse(word: &str) -> Option<Self> {
		match word.trim() {
			"local" => Some(Self::Local),
			"cloud" => Some(Self::Cloud),
			_ => None,
		}
	}
}

/// The shape of an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aspect {
	Square,
	Landscape,
	Portrait,
}

impl Aspect {
	/// `square`, `landscape` (also `wide`, `16:9`) or `portrait` (also `tall`, `9:16`). Empty is
	/// square.
	fn parse(word: &str) -> Result<Self, Error> {
		match word.trim().to_ascii_lowercase().as_str() {
			"" | "square" | "1:1" => Ok(Self::Square),
			"landscape" | "wide" | "16:9" => Ok(Self::Landscape),
			"portrait" | "tall" | "9:16" => Ok(Self::Portrait),
			other => Err(format!(
				"aspect {other:?} is not one of square, landscape and portrait"
			)
			.into()),
		}
	}

	/// How many pixels each engine gives it.
	fn size(self, engine: Engine) -> (u32, u32) {
		match (self, engine) {
			(Self::Square, Engine::Local) => (512, 512),
			(Self::Landscape, Engine::Local) => (576, 384),
			(Self::Portrait, Engine::Local) => (384, 576),
			(Self::Square, Engine::Cloud) => (1024, 1024),
			(Self::Landscape, Engine::Cloud) => (1536, 1024),
			(Self::Portrait, Engine::Cloud) => (1024, 1536),
		}
	}
}

/// What a session has to draw with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Setup {
	/// The provider's image model, when it has one.
	cloud: Option<cloud::Cloud>,
}

static SETUP: RwLock<Option<Setup>> = RwLock::new(None);

/// What the session was configured with. Before that, or in a session that never is, nothing.
fn setup() -> Setup {
	SETUP
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone()
		.unwrap_or_default()
}

/// Whether `address` is OpenAI's own, named outright: the one other place its image model is
/// had without naming it.
fn is_openai(address: &str) -> bool {
	address
		.trim()
		.trim_start_matches("https://")
		.trim_start_matches("http://")
		.starts_with("api.openai.com/")
}

/// The provider's image model, when it has one, as the configuration leaves it.
fn cloud_for(env: &Env) -> Option<cloud::Cloud> {
	let named = env.image_model.clone();
	let address = env.base_url.trim().to_string();
	match env.provider {
		// The model on this machine sends nothing anywhere, and Anthropic has no image model.
		Provider::Local | Provider::Anthropic => None,
		Provider::OpenAi => Some(cloud::Cloud {
			base_url: if address.is_empty() {
				OPENAI_BASE.to_string()
			} else {
				address
			},
			api_key: env.api_key.clone(),
			model: named.unwrap_or_else(|| GPT_IMAGE.to_string()),
		}),
		// Another endpoint speaks the Images API only once a model is named for it, unless it is
		// OpenAI's own address written out.
		Provider::Compatible => {
			let model = named.or_else(|| is_openai(&address).then(|| GPT_IMAGE.to_string()));
			model.map(|model| cloud::Cloud {
				base_url: address,
				api_key: env.api_key.clone(),
				model,
			})
		}
	}
}

/// Note what the session can draw with. Said once, before the first prompt.
pub fn configure(env: &Env) {
	let cloud = cloud_for(env);
	*SETUP.write().unwrap_or_else(|error| error.into_inner()) = Some(Setup { cloud });
}

/// Whether an image can be drawn here at all.
pub fn available() -> bool {
	setup().cloud.is_some() || local::SUPPORTED
}

/// Which engine draws, and at what size.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Plan {
	pub engine: Engine,
	/// The shape asked for. A service that will not take it draws a square instead.
	pub aspect: Aspect,
	pub width: u32,
	pub height: u32,
	/// What draws, as a line says it: `local sd-turbo` or `cloud gpt-image-1`.
	named: String,
	/// What one image costs, when that is known before it is drawn.
	price: Option<f64>,
	/// What the first image drawn on this machine still has to fetch, in bytes.
	left_to_fetch: u64,
}

impl Plan {
	/// `local sd-turbo` or `cloud gpt-image-1`.
	pub(crate) fn engine_name(&self) -> String {
		self.named.clone()
	}

	/// One line for the approval prompt: what draws, how big, and what it costs.
	pub(crate) fn describe(&self) -> String {
		let shape = format!("{}×{}", self.width, self.height);
		match self.engine {
			Engine::Local => {
				let mut line =
					format!("{} · {shape} · on this machine, nothing to pay", self.named);
				if self.left_to_fetch > 0 {
					let gigabytes = self.left_to_fetch as f64 / 1_000_000_000.0;
					line.push_str(&format!(
						" · the first image downloads {gigabytes:.1} GB, once"
					));
				}
				line
			}
			Engine::Cloud => {
				let price = self
					.price
					.map(|usd| format!("about ${usd:.3}"))
					.unwrap_or_else(|| "at the service's price".to_string());
				format!("{} · {shape} · {price}", self.named)
			}
		}
	}
}

/// Which engine draws, as the model asked or by default: the cloud when the provider has an
/// image model, the machine otherwise. `engine_here` says whether this platform has a build of
/// the engine, and `left` is what its first image still has to fetch.
pub(crate) fn planned(
	cloud: Option<&cloud::Cloud>,
	engine_here: bool,
	left: u64,
	engine: &str,
	aspect: &str,
) -> Result<Plan, Error> {
	let aspect = Aspect::parse(aspect)?;
	let engine = Engine::parse(engine).unwrap_or(if cloud.is_some() {
		Engine::Cloud
	} else {
		Engine::Local
	});
	match engine {
		Engine::Cloud if cloud.is_none() => {
			return Err(
				"no image model is configured for this provider. Name one with `image_model` in a \
				 config file, or draw with engine \"local\""
					.into(),
			);
		}
		Engine::Local if !engine_here => {
			return Err(
				"stable-diffusion.cpp has no build for this platform, so an image can only be \
				 drawn in the cloud"
					.into(),
			);
		}
		_ => {}
	}
	let (width, height) = aspect.size(engine);
	let (named, price, left_to_fetch) = match engine {
		Engine::Local => (format!("local {}", local::MODEL), None, left),
		Engine::Cloud => {
			let Some(cloud) = cloud else {
				return Err(
					"no image model is configured for this provider. Name one with `image_model` in \
					 a config file, or draw with engine \"local\""
						.into(),
				);
			};
			(cloud.named(), cloud.estimate((width, height)), 0)
		}
	};
	Ok(Plan {
		engine,
		aspect,
		width,
		height,
		named,
		price,
		left_to_fetch,
	})
}

/// The same, for this session and this machine.
pub(crate) fn plan(engine: &str, aspect: &str) -> Result<Plan, Error> {
	let setup = setup();
	planned(
		setup.cloud.as_ref(),
		local::SUPPORTED,
		local::outstanding(),
		engine,
		aspect,
	)
}

/// An image that has been drawn.
#[derive(Debug, PartialEq)]
pub(crate) struct Drawing {
	pub png: Vec<u8>,
	/// The size it came out at, read from the file.
	pub width: u32,
	pub height: u32,
	/// What it cost, when that is known.
	pub cost_usd: Option<f64>,
	/// The service would take only a square, so that is what was drawn.
	pub square: bool,
	pub seconds: f64,
}

/// Draw `prompt` as `plan` says.
pub(crate) async fn draw(plan: &Plan, prompt: &str) -> Result<Drawing, Error> {
	let started = Instant::now();
	let (png, cost_usd, square) = match plan.engine {
		Engine::Local => (
			local::draw(prompt, plan.width, plan.height).await?,
			None,
			false,
		),
		Engine::Cloud => {
			let setup = setup();
			let cloud = setup
				.cloud
				.as_ref()
				.ok_or_else(|| "no image model is configured for this provider".to_string())?;
			let drawn = cloud::draw(cloud, prompt, (plan.width, plan.height)).await?;
			(drawn.png, drawn.cost_usd, drawn.square)
		}
	};
	let (width, height) = png_size(&png).ok_or("the image came back as no PNG this reads")?;
	Ok(Drawing {
		png,
		width,
		height,
		cost_usd,
		square,
		seconds: started.elapsed().as_secs_f64(),
	})
}

/// The size in a PNG's header, where every PNG keeps it.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
	if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
		return None;
	}
	let width = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
	let height = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
	Some((width, height))
}

/// What the approval prompt shows for an `image_gen` call: the prompt, where the file goes, and
/// what draws it. `None` for any other tool, and for a call that cannot be drawn as it asks:
/// those are described as every call is.
pub fn approval(tool: &str, args: &str) -> Option<String> {
	let setup = setup();
	approval_with(
		setup.cloud.as_ref(),
		local::SUPPORTED,
		local::outstanding(),
		tool,
		args,
	)
}

fn approval_with(
	cloud: Option<&cloud::Cloud>,
	engine_here: bool,
	left: u64,
	tool: &str,
	args: &str,
) -> Option<String> {
	if tool != "image_gen" {
		return None;
	}
	let args: generate::ImageGenArgs = serde_json::from_str(args).ok()?;
	let prompt = args.prompt.trim();
	let plan = planned(
		cloud,
		engine_here,
		left,
		args.engine.as_deref().unwrap_or_default(),
		args.aspect.as_deref().unwrap_or_default(),
	)
	.ok()?;
	let path = args
		.path
		.as_deref()
		.map(str::trim)
		.filter(|path| !path.is_empty())
		.map(str::to_string)
		.unwrap_or_else(|| generate::default_path(prompt));
	Some(format!(
		"{} · {path} · {}",
		one_line(prompt, 100),
		plan.describe()
	))
}

/// The first line of `text`, its runs of spaces folded, cut to `max` characters with an ellipsis.
fn one_line(text: &str, max: usize) -> String {
	let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
	if flat.chars().count() <= max {
		return flat;
	}
	let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
	format!("{cut}…")
}

/// What is being fetched or drawn while the tool runs, for the screen. The session's loop takes
/// them as they come.
static NOTES: Mutex<Notes> = Mutex::new(Notes(Vec::new()));

/// The notes made while a tool ran, in the order they came.
struct Notes(Vec<String>);

impl Notes {
	fn push(&mut self, text: String) {
		self.0.push(text);
	}

	/// The notes made since the last look, oldest first.
	fn take(&mut self) -> Vec<String> {
		std::mem::take(&mut self.0)
	}
}

pub(crate) fn note(text: String) {
	if let Ok(mut notes) = NOTES.lock() {
		notes.push(text);
	}
}

/// The notes made since the last look, oldest first.
pub fn take_notes() -> Vec<String> {
	NOTES
		.lock()
		.map(|mut notes| notes.take())
		.unwrap_or_default()
}

#[cfg(test)]
mod tests;
