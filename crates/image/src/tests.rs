use std::sync::{Mutex, MutexGuard};

use super::*;

fn a_cloud(model: &str) -> cloud::Cloud {
	cloud::Cloud {
		base_url: "https://api.openai.com/v1".to_string(),
		api_key: "sk-not-a-key".to_string(),
		model: model.to_string(),
	}
}

fn cloud_of(toml: &str) -> Option<cloud::Cloud> {
	cloud_for(&Env::from_toml_str(toml).unwrap())
}

/// Puts the session's configuration back to "nothing" when a test is done with it.
struct Unconfigured;

impl Drop for Unconfigured {
	fn drop(&mut self) {
		*SETUP.write().unwrap_or_else(|error| error.into_inner()) = None;
	}
}

/// The session's configuration is one global for the whole process, so the tests that configure
/// or read it take turns on this lock: tests run side by side, and two of them holding the
/// session at once would assert against each other's setup.
static SETUP_TURN: Mutex<()> = Mutex::new(());

fn a_setup_turn() -> MutexGuard<'static, ()> {
	SETUP_TURN.lock().unwrap_or_else(|error| error.into_inner())
}

#[test]
fn each_provider_gets_the_image_model_it_can_have() {
	let openai = cloud_of("personal = \"sk-ok\"\nimage_model = \"dall-e-3\"").unwrap();
	assert_eq!(openai.base_url, "https://api.openai.com/v1");
	assert_eq!(openai.model, "dall-e-3");
	assert_eq!(cloud_of("personal = \"sk-ok\"").unwrap().model, GPT_IMAGE);
	// Another endpoint has one only when a model is named for it, unless it is OpenAI's own
	// address written out.
	assert!(cloud_of("personal = \"sk-ok\"\nor_url = \"https://proxy.example/v1\"").is_none());
	assert_eq!(
		cloud_of("personal = \"sk-ok\"\nor_url = \"https://api.openai.com/v1\"")
			.unwrap()
			.model,
		GPT_IMAGE
	);
	assert!(
		cloud_of("personal = \"sk-ok\"\nor_url = \"https://openrouter.ai/api/v1\"").is_none()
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
fn configuring_keeps_what_the_provider_has() {
	let _turn = a_setup_turn();
	let _unconfigured = Unconfigured;
	assert!(
		!available() || local::SUPPORTED,
		"nothing is configured yet"
	);
	configure(&Env::from_toml_str("personal = \"sk-ok\"").unwrap());
	assert_eq!(
		setup().cloud.map(|cloud| cloud.model),
		Some(GPT_IMAGE.to_string())
	);
	assert!(available());
	configure(&Env::from_toml_str("provider = \"local\"").unwrap());
	assert_eq!(setup().cloud, None);
	// With nothing from a provider, an image can be drawn only where the engine has a build.
	assert_eq!(available(), local::SUPPORTED);
}

#[test]
fn each_configuring_test_sees_only_its_own_setup() {
	let _turn = a_setup_turn();
	let _unconfigured = Unconfigured;
	configure(
		&Env::from_toml_str("personal = \"sk-ok\"\nimage_model = \"some-image-model\"")
			.unwrap(),
	);
	assert_eq!(
		setup().cloud.map(|cloud| cloud.model),
		Some("some-image-model".to_string())
	);
}

#[test]
fn the_engine_is_which_was_asked_or_whichever_is_there() {
	// With no cloud model, the default is the machine, and the cloud is refused with the way
	// out in the message.
	assert_eq!(
		planned(None, true, 0, "local", "").unwrap().engine,
		Engine::Local
	);
	assert_eq!(
		planned(None, true, 0, "", "").unwrap().engine,
		Engine::Local
	);
	assert_eq!(
		planned(None, true, 0, "auto", "").unwrap().engine,
		Engine::Local
	);
	let refused = planned(None, true, 0, "cloud", "").unwrap_err();
	assert!(refused.to_string().contains("image_model"), "{refused}");

	// With a cloud model, that is the default, and the machine is asked for by name.
	let gpt = a_cloud(GPT_IMAGE);
	assert_eq!(
		planned(Some(&gpt), true, 0, "", "").unwrap().engine,
		Engine::Cloud
	);
	assert_eq!(
		planned(Some(&gpt), true, 0, "local", "").unwrap().engine,
		Engine::Local
	);

	// A platform with no build of the engine draws in the cloud only.
	let refused = planned(Some(&gpt), false, 0, "local", "").unwrap_err();
	assert!(
		refused.to_string().contains("no build for this platform"),
		"{refused}"
	);
	assert_eq!(
		planned(Some(&gpt), false, 0, "", "").unwrap().engine,
		Engine::Cloud
	);
	// With neither, there is no way to draw, and it is said which one is missing.
	let refused = planned(None, false, 0, "local", "").unwrap_err();
	assert!(
		refused.to_string().contains("no build for this platform"),
		"{refused}"
	);
	let refused = planned(None, false, 0, "", "").unwrap_err();
	assert!(
		refused.to_string().contains("no build for this platform"),
		"{refused}"
	);
	let refused = planned(None, false, 0, "cloud", "").unwrap_err();
	assert!(refused.to_string().contains("image_model"), "{refused}");
}

#[test]
fn a_plan_says_what_draws_how_big_and_what_it_costs() {
	let gpt = a_cloud(GPT_IMAGE);
	let square = planned(Some(&gpt), true, 0, "", "").unwrap();
	assert_eq!((square.width, square.height), (1024, 1024));
	assert_eq!(square.aspect, Aspect::Square);
	assert_eq!(square.engine_name(), "cloud gpt-image-1");
	assert_eq!(
		square.describe(),
		"cloud gpt-image-1 · 1024×1024 · about $0.011"
	);
	let tall = planned(Some(&gpt), true, 0, "", "portrait").unwrap();
	assert_eq!((tall.width, tall.height), (1024, 1536));
	assert_eq!(tall.aspect, Aspect::Portrait);
	assert!(
		tall.describe().ends_with("about $0.016"),
		"{}",
		tall.describe()
	);
	// A model with no price this can vouch for says so instead of guessing.
	let other = a_cloud("some-image-model");
	assert_eq!(
		planned(Some(&other), true, 0, "", "").unwrap().describe(),
		"cloud some-image-model · 1024×1024 · at the service's price"
	);

	let wide = planned(None, true, 0, "local", "wide").unwrap();
	assert_eq!((wide.width, wide.height), (576, 384));
	assert_eq!(wide.aspect, Aspect::Landscape);
	assert_eq!(wide.engine_name(), "local sd-turbo");
	assert_eq!(
		wide.describe(),
		"local sd-turbo · 576×384 · on this machine, nothing to pay"
	);
	assert_eq!(
		planned(None, true, 0, "local", "9:16").unwrap().aspect,
		Aspect::Portrait
	);
	// Before the first image, it says what is still to be fetched.
	assert_eq!(
		planned(None, true, 2_605_529_517, "local", "")
			.unwrap()
			.describe(),
		"local sd-turbo · 512×512 · on this machine, nothing to pay · the first image \
			 downloads 2.6 GB, once"
	);

	assert!(
		planned(None, true, 0, "", "round")
			.unwrap_err()
			.to_string()
			.contains("square, landscape and portrait")
	);
}

#[test]
fn an_approval_shows_the_prompt_the_file_and_the_engine() {
	let gpt = a_cloud(GPT_IMAGE);
	let said = approval_with(
		Some(&gpt),
		true,
		0,
		"image_gen",
		r#"{"prompt":"a red fox in the snow","aspect":"landscape"}"#,
	)
	.unwrap();
	assert_eq!(
		said,
		"a red fox in the snow · images/a-red-fox-in-the-snow.png · cloud gpt-image-1 · 1536×1024 · about $0.016"
	);
	let named = approval_with(
		Some(&gpt),
		true,
		0,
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
	let said = approval_with(
		Some(&gpt),
		true,
		0,
		"image_gen",
		&format!(r#"{{"prompt":"{long}"}}"#),
	)
	.unwrap();
	assert!(
		said.starts_with("word word word") && said.contains('…'),
		"{said}"
	);
	// Any other tool, what cannot be read, and what cannot be drawn as it asks are described
	// as any other call is.
	assert!(
		approval_with(
			Some(&gpt),
			true,
			0,
			"swarm_orchestrate",
			r#"{"prompt":"a teapot"}"#
		)
		.is_none()
	);
	assert!(approval_with(Some(&gpt), true, 0, "image_gen", "not json").is_none());
	assert!(
		approval_with(Some(&gpt), true, 0, "image_gen", r#"{"engine":"cloud"}"#).is_none(),
		"no prompt in it"
	);
	// Nothing to draw with on a machine with no build of the engine.
	assert!(approval_with(None, false, 0, "image_gen", r#"{"prompt":"a teapot"}"#).is_none());
}

// A pile of its own: another test's notes, made in parallel, are not in it.
#[test]
fn notes_pile_up_until_the_loop_takes_them() {
	let mut notes = Notes(Vec::new());
	notes.push("fetching the image engine (25 MB, once)".to_string());
	notes.push("drawing with sd-turbo on this machine: 512×512".to_string());
	let taken = notes.take();
	assert_eq!(taken.len(), 2, "{taken:?}");
	assert!(taken[1].starts_with("drawing with sd-turbo"));
	assert!(notes.take().is_empty());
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

#[test]
fn a_drawn_price_is_published_on_the_call_and_an_unpriced_one_publishes_nothing() {
	let priced = Drawing {
		png: Vec::new(),
		width: 1024,
		height: 1024,
		cost_usd: Some(0.010),
		square: false,
		seconds: 1.0,
	};
	let mut ctx = ToolContext::new();
	generate::publish_price(&mut ctx, &priced);
	assert_eq!(
		ctx.result::<ToolCostUsd>().unwrap(),
		Some(ToolCostUsd(0.010)),
		"what the service charged rides on the call"
	);

	// The local engine charges nothing and nothing prices it: no cost is published, and the
	// ledger's row for the call keeps none.
	let unpriced = Drawing {
		png: Vec::new(),
		width: 512,
		height: 512,
		cost_usd: None,
		square: false,
		seconds: 1.0,
	};
	let mut ctx = ToolContext::new();
	generate::publish_price(&mut ctx, &unpriced);
	assert!(ctx.result::<ToolCostUsd>().unwrap().is_none());
}

use refinery_base::ToolCostUsd;
use rig::tool::ToolContext;
