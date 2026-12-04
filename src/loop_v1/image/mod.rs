//! Drawing an image for the workspace: on this machine with SD-Turbo, or on the provider's
//! image model. Which of the two are on offer comes from the configuration.
//!
//! [`local`] fetches the engine and the model the first time an image is drawn, and says on
//! screen what it is fetching; [`cloud`] calls the provider's Images API with the session's key.

pub(crate) mod cloud;
mod fetch;
pub(crate) mod local;
mod zip;

use std::{
	sync::{Mutex, RwLock},
	time::Instant,
};

#[cfg(test)]
use std::sync::MutexGuard;

use crate::loop_v1::dotenv::{Env, Provider};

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

	fn name(self) -> String {
		match self {
			Self::Local => format!("local {}", local::MODEL),
			Self::Cloud => setup().cloud.map(|cloud| cloud.named()).unwrap_or_default(),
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
	fn parse(word: &str) -> Result<Self, String> {
		match word.trim().to_ascii_lowercase().as_str() {
			"" | "square" | "1:1" => Ok(Self::Square),
			"landscape" | "wide" | "16:9" => Ok(Self::Landscape),
			"portrait" | "tall" | "9:16" => Ok(Self::Portrait),
			other => Err(format!(
				"aspect {other:?} is not one of square, landscape and portrait"
			)),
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

/// Note what the session can draw with. Said once, before the first prompt.
pub(crate) fn configure(env: &Env) {
	let named = env.image_model.clone();
	let address = env.base_url.trim().to_string();
	let cloud = match env.provider {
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
	};
	*SETUP.write().unwrap_or_else(|error| error.into_inner()) = Some(Setup { cloud });
}

/// Whether an image can be drawn here at all.
pub(crate) fn available() -> bool {
	setup().cloud.is_some() || local::SUPPORTED
}

/// Which engine draws, and at what size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
	pub engine: Engine,
	/// The shape asked for. A service that will not take it draws a square instead.
	pub aspect: Aspect,
	pub width: u32,
	pub height: u32,
}

impl Plan {
	/// `local sd-turbo` or `cloud gpt-image-1`.
	pub(crate) fn engine_name(&self) -> String {
		self.engine.name()
	}

	/// One line for the approval prompt: what draws, how big, and what it costs.
	pub(crate) fn describe(&self) -> String {
		let shape = format!("{}×{}", self.width, self.height);
		match self.engine {
			Engine::Local => {
				let mut line = format!(
					"{} · {shape} · on this machine, nothing to pay",
					self.engine_name()
				);
				let left = local::outstanding();
				if left > 0 {
					let gigabytes = left as f64 / 1_000_000_000.0;
					line.push_str(&format!(
						" · the first image downloads {gigabytes:.1} GB, once"
					));
				}
				line
			}
			Engine::Cloud => {
				let price = setup()
					.cloud
					.as_ref()
					.and_then(|cloud| cloud.estimate((self.width, self.height)))
					.map(|usd| format!("about ${usd:.3}"))
					.unwrap_or_else(|| "at the service's price".to_string());
				format!("{} · {shape} · {price}", self.engine_name())
			}
		}
	}
}

/// Which engine draws, as the model asked or by default: the cloud when the provider has an
/// image model, the machine otherwise.
pub(crate) fn plan(engine: &str, aspect: &str) -> Result<Plan, String> {
	let aspect = Aspect::parse(aspect)?;
	let engine = Engine::parse(engine).unwrap_or(if setup().cloud.is_some() {
		Engine::Cloud
	} else {
		Engine::Local
	});
	match engine {
		Engine::Cloud if setup().cloud.is_none() => {
			return Err(
				"no image model is configured for this provider. Name one with `image_model` in a \
				 config file, or draw with engine \"local\""
					.to_string(),
			);
		}
		Engine::Local if !local::SUPPORTED => {
			return Err(
				"stable-diffusion.cpp has no build for this platform, so an image can only be \
				 drawn in the cloud"
					.to_string(),
			);
		}
		_ => {}
	}
	let (width, height) = aspect.size(engine);
	Ok(Plan {
		engine,
		aspect,
		width,
		height,
	})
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
pub(crate) async fn draw(plan: &Plan, prompt: &str) -> Result<Drawing, String> {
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
/// what draws it. `None` for any other tool, and for a call that cannot be read: those are
/// described as every call is.
pub(crate) fn approval(tool: &str, args: &str) -> Option<String> {
	if tool != "image_gen" {
		return None;
	}
	let args: crate::loop_v1::tools::image_gen::ImageGenArgs =
		serde_json::from_str(args).ok()?;
	let prompt = args.prompt.trim();
	let plan = plan(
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
		.unwrap_or_else(|| crate::loop_v1::tools::image_gen::default_path(prompt));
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
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(crate) fn note(text: String) {
	if let Ok(mut notes) = NOTES.lock() {
		notes.push(text);
	}
}

/// The notes made since the last look, oldest first.
pub(crate) fn take_notes() -> Vec<String> {
	NOTES
		.lock()
		.map(|mut notes| std::mem::take(&mut *notes))
		.unwrap_or_default()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The session is configured once for all, so the tests that set it take turns, and each
	/// holds this until it is done.
	fn turn() -> MutexGuard<'static, ()> {
		static TAKE_TURNS: Mutex<()> = Mutex::new(());
		TAKE_TURNS.lock().unwrap_or_else(|error| error.into_inner())
	}

	fn configured(cloud: Option<(&str, &str)>) {
		*SETUP.write().unwrap_or_else(|error| error.into_inner()) = Some(Setup {
			cloud: cloud.map(|(model, key)| cloud::Cloud {
				base_url: "https://api.openai.com/v1".to_string(),
				api_key: key.to_string(),
				model: model.to_string(),
			}),
		});
	}

	fn cloud_of(toml: &str) -> Option<cloud::Cloud> {
		let env = Env::from_toml_str(toml).unwrap();
		configure(&env);
		setup().cloud
	}

	#[test]
	fn each_provider_gets_the_image_model_it_can_have() {
		let _turn = turn();
		let openai = cloud_of("personal = \"sk-ok\"\nimage_model = \"dall-e-3\"").unwrap();
		assert_eq!(openai.base_url, "https://api.openai.com/v1");
		assert_eq!(openai.model, "dall-e-3");
		assert_eq!(cloud_of("personal = \"sk-ok\"").unwrap().model, GPT_IMAGE);
		// Another endpoint has one only when a model is named for it, unless it is OpenAI's own
		// address written out.
		assert!(
			cloud_of("personal = \"sk-ok\"\nor_url = \"https://proxy.example/v1\"").is_none()
		);
		assert_eq!(
			cloud_of("personal = \"sk-ok\"\nor_url = \"https://api.openai.com/v1\"")
				.unwrap()
				.model,
			GPT_IMAGE
		);
		assert!(
			cloud_of("personal = \"sk-ok\"\nor_url = \"https://openrouter.ai/api/v1\"")
				.is_none()
		);
		assert_eq!(
			cloud_of("personal = \"sk-ok\"\nor_url = \"https://openrouter.ai/api/v1\"\nimage_model = \"some-image-model\"")
				.unwrap()
				.model,
			"some-image-model"
		);
		// The model on this machine sends nothing anywhere, and Anthropic has no image model.
		assert!(cloud_of("provider = \"local\"").is_none());
		assert!(cloud_of("personal = \"sk-ant-ok\"\nimage_model = \"gpt-image-1\"").is_none());
	}

	#[test]
	fn the_engine_is_which_was_asked_or_whichever_is_there() {
		let _turn = turn();
		configured(None);
		assert_eq!(plan("local", "").unwrap().engine, Engine::Local);
		// With no cloud model, the default is the machine, and the cloud is refused with the way
		// out in the message.
		assert_eq!(plan("", "").unwrap().engine, Engine::Local);
		assert_eq!(plan("auto", "").unwrap().engine, Engine::Local);
		let refused = plan("cloud", "").unwrap_err();
		assert!(refused.contains("image_model"), "{refused}");

		configured(Some(("gpt-image-1", "sk-ok")));
		assert_eq!(plan("", "").unwrap().engine, Engine::Cloud);
		assert_eq!(plan("local", "").unwrap().engine, Engine::Local);
	}

	#[test]
	fn a_plan_says_what_draws_how_big_and_what_it_costs() {
		let _turn = turn();
		configured(Some(("gpt-image-1", "sk-ok")));
		let square = plan("", "").unwrap();
		assert_eq!((square.width, square.height), (1024, 1024));
		assert_eq!(square.aspect, Aspect::Square);
		assert_eq!(
			square.describe(),
			"cloud gpt-image-1 · 1024×1024 · about $0.011"
		);
		let tall = plan("", "portrait").unwrap();
		assert_eq!((tall.width, tall.height), (1024, 1536));
		assert_eq!(tall.aspect, Aspect::Portrait);
		assert!(
			tall.describe().ends_with("about $0.016"),
			"{}",
			tall.describe()
		);
		// A model with no price this can vouch for says so instead of guessing.
		configured(Some(("some-image-model", "sk-ok")));
		assert_eq!(
			plan("", "").unwrap().describe(),
			"cloud some-image-model · 1024×1024 · at the service's price"
		);

		let wide = plan("local", "wide").unwrap();
		assert_eq!((wide.width, wide.height), (576, 384));
		assert_eq!(wide.aspect, Aspect::Landscape);
		assert_eq!(plan("local", "9:16").unwrap().aspect, Aspect::Portrait);
		let said = wide.describe();
		assert!(
			said.starts_with("local sd-turbo · 576×384 · on this machine, nothing to pay"),
			"{said}"
		);

		assert!(
			plan("", "round")
				.unwrap_err()
				.contains("square, landscape and portrait")
		);
	}

	#[test]
	fn an_approval_shows_the_prompt_the_file_and_the_engine() {
		let _turn = turn();
		configured(Some(("gpt-image-1", "sk-ok")));
		let said = approval(
			"image_gen",
			r#"{"prompt":"a red fox in the snow","aspect":"landscape"}"#,
		)
		.unwrap();
		assert_eq!(
			said,
			"a red fox in the snow · images/a-red-fox-in-the-snow.png · cloud gpt-image-1 · 1536×1024 · about $0.016"
		);
		let named = approval(
			"image_gen",
			r#"{"prompt":"a teapot","path":"docs/teapot.png","engine":"local"}"#,
		)
		.unwrap();
		assert!(
			named.starts_with("a teapot · docs/teapot.png · local sd-turbo"),
			"{named}"
		);
		// A long prompt is cut to one line.
		let long = "word ".repeat(60);
		let said = approval("image_gen", &format!(r#"{{"prompt":"{long}"}}"#)).unwrap();
		assert!(
			said.starts_with("word word word") && said.contains('…'),
			"{said}"
		);
		// Any other tool, and what cannot be read, is described as any other call is.
		assert!(approval("swarm_orchestrate", r#"{"prompt":"a teapot"}"#).is_none());
		assert!(approval("image_gen", "not json").is_none());
		assert!(
			approval("image_gen", r#"{"engine":"cloud"}"#).is_none(),
			"no prompt in it"
		);
	}

	#[test]
	fn notes_pile_up_until_the_loop_takes_them() {
		note("fetching the image engine (25 MB, once)".to_string());
		note("drawing with sd-turbo on this machine: 512×512".to_string());
		let taken = take_notes();
		assert_eq!(taken.len(), 2, "{taken:?}");
		assert!(taken[1].starts_with("drawing with sd-turbo"));
		assert!(take_notes().is_empty());
	}

	#[test]
	fn the_size_is_read_from_the_png_header() {
		let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
		png.extend_from_slice(&13u32.to_be_bytes());
		png.extend_from_slice(b"IHDR");
		png.extend_from_slice(&576u32.to_be_bytes());
		png.extend_from_slice(&384u32.to_be_bytes());
		assert_eq!(png_size(&png), Some((576, 384)));
		assert_eq!(png_size(b"\x89PNG\r\n\x1a\n"), None);
		assert_eq!(png_size(b"not a png"), None);
	}
}
