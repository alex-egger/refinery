//! An image from the provider's image model, over the OpenAI Images API.
//!
//! The call is made directly, with the session's key and address, and what it cost is read off
//! the answer when the service gives it.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::note;
use refinery_base::Error;
use refinery_base::error::Context as _;

/// How long one image gets. At low quality it takes seconds; a busy service takes longer.
const WAIT: Duration = Duration::from_secs(180);
/// The most an image may weigh on its way back.
const MOST_BYTES: usize = 25 * 1024 * 1024;
/// The one shape every image model takes.
const SQUARE: (u32, u32) = (1024, 1024);
/// What OpenAI charges for a million output tokens of `gpt-image-1`.
const GPT_IMAGE_DOLLARS_PER_MILLION: f64 = 40.0;
/// The output tokens one `gpt-image-1` image takes at low quality, for an answer that does not
/// say: 272 for a square, 408 for the two longer shapes.
const GPT_IMAGE_LOW_TOKENS: [(u32, u32, u64); 3] =
	[(1024, 1024, 272), (1536, 1024, 408), (1024, 1536, 408)];

/// A provider's image model, as the configuration leaves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cloud {
	/// Ending in `/v1`, as the chat and responses endpoints are addressed from.
	pub base_url: String,
	pub api_key: String,
	pub model: String,
}

impl Cloud {
	/// `cloud gpt-image-1`, for a line on screen.
	pub(crate) fn named(&self) -> String {
		format!("cloud {}", self.model)
	}

	/// What one image at `size` costs, when that can be known before it is drawn. Only
	/// `gpt-image-1` has a price this can vouch for: a cent at low quality.
	pub(crate) fn estimate(&self, size: (u32, u32)) -> Option<f64> {
		if self.model != "gpt-image-1" {
			return None;
		}
		let (_, _, tokens) = GPT_IMAGE_LOW_TOKENS
			.iter()
			.find(|(width, height, _)| (*width, *height) == size)?;
		Some(*tokens as f64 * GPT_IMAGE_DOLLARS_PER_MILLION / 1_000_000.0)
	}

	/// The family takes a quality, and its lowest is a cent an image and sharp enough.
	fn quality(&self) -> Option<&'static str> {
		self.model.starts_with("gpt-image").then_some("low")
	}
}

/// An image that came back.
#[derive(Debug, PartialEq)]
pub(crate) struct Drawn {
	pub png: Vec<u8>,
	/// What it cost, when the service said or its price list does.
	pub cost_usd: Option<f64>,
	/// The service's own wording of the prompt, when it changed it.
	pub revised_prompt: Option<String>,
	/// The service would take only a square, so that is what was asked for.
	pub square: bool,
}

/// A request that ended in no image: the status the service answered with, 0 when it did not
/// answer, and why.
#[derive(Debug, Default, PartialEq, Eq)]
struct Refused {
	status: u16,
	message: String,
}

fn client() -> Result<reqwest::Client, Error> {
	refinery_base::install_tls_provider();
	reqwest::Client::builder()
		.connect_timeout(Duration::from_secs(30))
		// The whole request, answer included: `request` bounds only the wait for the headers,
		// and `fetched` bounds nothing at all without this.
		.timeout(WAIT)
		.build()
		.context("HTTP client setup failed")
}

/// A client for an address the service named, not one this session configured: the public
/// internet only, and no proxy between this and the name, so the address it resolves to is the one
/// that is vetted. The call to the service itself keeps its own client and its proxy.
fn guarded_client() -> Result<reqwest::Client, Error> {
	refinery_base::install_tls_provider();
	refinery_tools::http::guarded(
		reqwest::Client::builder()
			.connect_timeout(Duration::from_secs(30))
			.timeout(WAIT),
	)
	.build()
	.context("HTTP client setup failed")
}

/// Ask for an image of `prompt` at `size`. A service that will not take the shape is asked for
/// a square instead, once.
pub(crate) fn draw<'a>(
	cloud: &'a Cloud,
	prompt: &'a str,
	size: (u32, u32),
) -> refinery_base::BoxedFuture<'a, Result<Drawn, Error>> {
	std::boxed::Box::pin(draw_chain(cloud, prompt, size))
}

async fn draw_chain(cloud: &Cloud, prompt: &str, size: (u32, u32)) -> Result<Drawn, Error> {
	draw_with(&client()?, cloud, prompt, size).await
}

async fn draw_with(
	client: &reqwest::Client,
	cloud: &Cloud,
	prompt: &str,
	size: (u32, u32),
) -> Result<Drawn, Error> {
	let wide = format!("{}x{}", size.0, size.1);
	note(format!(
		"drawing with {} on the provider's side: {}×{}",
		cloud.model, size.0, size.1
	));
	match request(client, cloud, prompt, &wide).await {
		Err(Refused {
			status: 400,
			message,
		}) if size != SQUARE && complains_of(&message, &wide) => {
			note(format!(
				"{} takes no {wide}: asking for a square",
				cloud.model
			));
			let mut drawn = request(client, cloud, prompt, "1024x1024")
				.await
				.map_err(|refused| refused.message)?;
			drawn.square = true;
			Ok(drawn)
		}
		other => other
			.map_err(|refused| refused.message)
			.map_err(Error::from),
	}
}

async fn request(
	client: &reqwest::Client,
	cloud: &Cloud,
	prompt: &str,
	size: &str,
) -> Result<Drawn, Refused> {
	let mut body = json!({ "model": cloud.model, "prompt": prompt, "n": 1, "size": size });
	if let Some(quality) = cloud.quality() {
		body["quality"] = Value::from(quality);
	}
	let sent = client
		.post(format!(
			"{}/images/generations",
			cloud.base_url.trim_end_matches('/')
		))
		.bearer_auth(&cloud.api_key)
		.json(&body)
		.send();
	let response = match tokio::time::timeout(WAIT, sent).await {
		Ok(Ok(response)) => response,
		Ok(Err(error)) => {
			return Err(Refused {
				status: 0,
				message: format!("could not reach the image model: {error}"),
			});
		}
		Err(_) => {
			return Err(Refused {
				status: 0,
				message: "no image in three minutes".to_string(),
			});
		}
	};
	let status = response.status().as_u16();
	let bytes = response.bytes().await.map_err(|error| Refused {
		status,
		message: format!("the image model's answer could not be read: {error}"),
	})?;
	if !(200..300).contains(&status) {
		return Err(Refused {
			status,
			message: complaint(&bytes),
		});
	}
	let answer: Answer = serde_json::from_slice(&bytes).map_err(|error| Refused {
		status,
		message: format!("the image model's answer was not one this reads: {error}"),
	})?;
	let image = answer.data.into_iter().next().ok_or(Refused {
		status,
		message: "the image model sent no image".to_string(),
	})?;
	let png = if let Some(encoded) = image.b64_json {
		refinery_base::base64::decode(&encoded).map_err(|message| Refused {
			status,
			message: message.to_string(),
		})?
	} else if let Some(url) = image.url {
		fetched(&url).await?
	} else {
		return Err(Refused {
			status,
			message: "the image model sent neither an image nor a place to get one"
				.to_string(),
		});
	};
	// Only `gpt-image-1`'s tokens are known to be worth what this counts them at.
	let cost_usd = answer
		.usage
		.filter(|_| cloud.model == "gpt-image-1")
		.map(|usage| usage.dollars())
		.or_else(|| shape(size).and_then(|shape| cloud.estimate(shape)));
	Ok(Drawn {
		png,
		cost_usd,
		revised_prompt: image.revised_prompt,
		square: false,
	})
}

/// An image the service keeps at an address of its own. Only over `https`, only from a name, and
/// only where the public internet is: an address on this machine, or a name that resolves to one,
/// is not the service's to send us to.
async fn fetched(url: &str) -> Result<Vec<u8>, Refused> {
	let refuse = |message: String| Refused { status: 0, message };
	let parsed = reqwest::Url::parse(url)
		.map_err(|_| refuse("the image model sent a malformed address".to_string()))?;
	let named = parsed
		.host_str()
		.is_some_and(|host| host.contains('.') && host.parse::<std::net::IpAddr>().is_err());
	if parsed.scheme() != "https" || !named {
		return Err(refuse(format!(
			"the image model sent an address this will not fetch: {url}"
		)));
	}
	let client = guarded_client().map_err(|error| refuse(error.to_string()))?;
	let mut response = client
		.get(url)
		.send()
		.await
		.and_then(reqwest::Response::error_for_status)
		.map_err(|error| {
			refuse(format!(
				"the image was not where the service put it: {error}"
			))
		})?;
	let mut png = Vec::new();
	while let Some(chunk) = response.chunk().await.map_err(|error| {
		refuse(format!(
			"the image could not be read from where the service put it: {error}"
		))
	})? {
		if png.len() + chunk.len() > MOST_BYTES {
			return Err(refuse("the image is larger than 25 MB".to_string()));
		}
		png.extend_from_slice(&chunk);
	}
	Ok(png)
}

/// What the service said went wrong, in its own words when it said.
fn complaint(body: &[u8]) -> String {
	let message = serde_json::from_slice::<Value>(body)
		.ok()
		.and_then(|value| value["error"]["message"].as_str().map(str::to_string));
	let text = message.unwrap_or_else(|| String::from_utf8_lossy(body).into_owned());
	let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
	flat.chars().take(300).collect()
}

/// Whether a complaint is about the shape asked for: a service that will not take it names it
/// in what it says.
fn complains_of(complaint: &str, size: &str) -> bool {
	complaint.contains(size)
}

/// `1024x1024` as a pair.
fn shape(size: &str) -> Option<(u32, u32)> {
	let (width, height) = size.split_once('x')?;
	Some((width.parse().ok()?, height.parse().ok()?))
}

#[derive(Deserialize)]
struct Answer {
	data: Vec<AnswerImage>,
	#[serde(default)]
	usage: Option<Usage>,
}

#[derive(Deserialize)]
struct AnswerImage {
	#[serde(default)]
	b64_json: Option<String>,
	#[serde(default)]
	url: Option<String>,
	#[serde(default)]
	revised_prompt: Option<String>,
}

#[derive(Deserialize)]
struct Usage {
	output_tokens: u64,
}

impl Usage {
	/// The image is what is paid for by the token; the prompt's own are a rounding error.
	fn dollars(&self) -> f64 {
		self.output_tokens as f64 * GPT_IMAGE_DOLLARS_PER_MILLION / 1_000_000.0
	}
}

#[cfg(test)]
mod tests;
