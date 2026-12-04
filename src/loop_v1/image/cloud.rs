//! An image from the provider's image model, over the OpenAI Images API.
//!
//! The call is made directly, with the session's key and address, and what it cost is read off
//! the answer when the service gives it.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::note;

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

fn client() -> Result<reqwest::Client, String> {
	crate::install_tls_provider();
	reqwest::Client::builder()
		.connect_timeout(Duration::from_secs(30))
		.build()
		.map_err(|e| format!("HTTP client setup failed: {e}"))
}

/// Ask for an image of `prompt` at `size`. A service that will not take the shape is asked for
/// a square instead, once.
pub(crate) async fn draw(
	cloud: &Cloud,
	prompt: &str,
	size: (u32, u32),
) -> Result<Drawn, String> {
	draw_with(&client()?, cloud, prompt, size).await
}

async fn draw_with(
	client: &reqwest::Client,
	cloud: &Cloud,
	prompt: &str,
	size: (u32, u32),
) -> Result<Drawn, String> {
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
		other => other.map_err(|refused| refused.message),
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
		crate::loop_v1::base64::decode(&encoded)
			.map_err(|message| Refused { status, message })?
	} else if let Some(url) = image.url {
		fetched(client, &url).await?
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

/// An image the service keeps at an address of its own. Only over `https`, and only from a
/// name: an address on this machine is not the service's to send us to.
async fn fetched(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, Refused> {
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
mod tests {
	use super::*;

	use std::io::{Read, Write};

	fn cloud(base_url: &str, model: &str) -> Cloud {
		Cloud {
			base_url: base_url.to_string(),
			api_key: "sk-not-a-key".to_string(),
			model: model.to_string(),
		}
	}

	/// A client for this machine alone: a proxy in the environment is not for it.
	fn local() -> reqwest::Client {
		crate::install_tls_provider();
		reqwest::Client::builder().no_proxy().build().unwrap()
	}

	/// A stand-in for the service on this machine. Each request is answered by `reply`, which
	/// is given the request as it came and how many came before.
	fn stand_in(reply: impl Fn(&str, usize) -> (u16, String) + Send + 'static) -> Cloud {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
		std::thread::spawn(move || {
			for (count, stream) in listener.incoming().take(3).enumerate() {
				let mut stream = stream.unwrap();
				stream
					.set_read_timeout(Some(Duration::from_secs(10)))
					.unwrap();
				let text = read_request(&mut stream);
				let (status, body) = reply(&text, count);
				let reason = if status == 200 { "OK" } else { "Bad Request" };
				write!(
					stream,
					"HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
					body.len()
				)
				.unwrap();
			}
		});
		cloud(&base_url, "gpt-image-1")
	}

	/// One request as the client sent it, headers and body.
	fn read_request(stream: &mut std::net::TcpStream) -> String {
		let mut text = Vec::new();
		let mut buffer = [0; 4096];
		while let Ok(read) = stream.read(&mut buffer) {
			if read == 0 {
				break;
			}
			text.extend_from_slice(&buffer[..read]);
			let length = String::from_utf8_lossy(&text)
				.lines()
				.find_map(|line| {
					line.strip_prefix("content-length:")
						.and_then(|value| value.trim().parse::<usize>().ok())
				})
				.unwrap_or(0);
			let body = text
				.windows(4)
				.position(|window| window == b"\r\n\r\n")
				.map_or(0, |at| text.len() - at - 4);
			if length > 0 && body >= length {
				break;
			}
		}
		String::from_utf8_lossy(&text).into_owned()
	}

	#[test]
	fn a_cost_is_known_for_gpt_image_one_and_no_other() {
		let gpt = cloud("https://api.openai.com/v1", "gpt-image-1");
		assert!((gpt.estimate((1024, 1024)).unwrap() - 0.01088).abs() < 1e-9);
		assert!((gpt.estimate((1536, 1024)).unwrap() - 0.01632).abs() < 1e-9);
		assert_eq!(gpt.estimate((512, 512)), None);
		assert_eq!(
			cloud("https://x/v1", "dall-e-3").estimate((1024, 1024)),
			None
		);
		assert_eq!(
			cloud("https://x/v1", "gpt-image-1").named(),
			"cloud gpt-image-1"
		);
		assert_eq!(gpt.quality(), Some("low"));
		assert_eq!(cloud("https://x/v1", "dall-e-3").quality(), None);
	}

	#[test]
	fn usage_and_complaints_are_read_off_the_answer() {
		let usage: Usage =
			serde_json::from_str(r#"{"input_tokens": 14, "output_tokens": 272}"#).unwrap();
		assert!((usage.dollars() - 0.01088).abs() < 1e-9);
		assert_eq!(
			complaint(
				br#"{"error":{"message":"Invalid value: '1536x1024'.","type":"invalid_request_error"}}"#
			),
			"Invalid value: '1536x1024'."
		);
		assert_eq!(
			complaint(br#"{"error":{"message":"bad\n request  here"}}"#),
			"bad request here",
			"one line, runs of space folded"
		);
		assert_eq!(complaint(b"gateway exploded"), "gateway exploded");
		assert_eq!(complaint(&[0xFF; 400]).chars().count(), 300);
		assert!(complains_of(
			"Invalid '1536x1024': supported values are '1024x1024' and '1792x1024'.",
			"1536x1024"
		));
		assert!(!complains_of("Your prompt was rejected.", "1536x1024"));
		assert_eq!(shape("1024x1536"), Some((1024, 1536)));
		assert_eq!(shape("big"), None);
	}

	#[tokio::test]
	async fn an_image_comes_back_decoded_priced_and_sent_with_a_key() {
		let png = b"\x89PNG\r\n\x1a\nnot really a picture".to_vec();
		let encoded = crate::loop_v1::base64::encode(&png);
		let service = stand_in(move |request, _| {
			assert!(
				request.starts_with("POST /v1/images/generations HTTP/1.1"),
				"{request}"
			);
			assert!(
				request
					.to_ascii_lowercase()
					.contains("authorization: bearer sk-not-a-key")
			);
			assert!(request.contains(r#""quality":"low""#), "{request}");
			assert!(request.contains(r#""size":"1024x1024""#), "{request}");
			(
				200,
				format!(
					r#"{{"created":1,"data":[{{"b64_json":"{encoded}","revised_prompt":"a teapot, enamel"}}],"usage":{{"input_tokens":12,"output_tokens":272,"input_tokens_details":{{"image_tokens":0,"text_tokens":12}}}}}}"#
				),
			)
		});
		let drawn = request(&local(), &service, "a teapot", "1024x1024")
			.await
			.unwrap();
		assert_eq!(drawn.png, png);
		assert!(
			(drawn.cost_usd.unwrap() - 0.01088).abs() < 1e-9,
			"priced by what it used"
		);
		assert_eq!(drawn.revised_prompt.as_deref(), Some("a teapot, enamel"));
		assert!(!drawn.square);
	}

	#[tokio::test]
	async fn a_shape_the_service_will_not_take_becomes_a_square() {
		let png = b"\x89PNG a square".to_vec();
		let encoded = crate::loop_v1::base64::encode(&png);
		let service = stand_in(move |request, count| {
			if request.contains(r#""size":"1536x1024""#) {
				assert_eq!(count, 0, "the longer shape is asked for first");
				(
					400,
					r#"{"error":{"message":"Invalid value: '1536x1024'.","type":"invalid_request_error"}}"#
						.to_string(),
				)
			} else {
				(200, format!(r#"{{"data":[{{"b64_json":"{encoded}"}}]}}"#))
			}
		});
		let drawn = draw_with(&local(), &service, "a teapot", (1536, 1024))
			.await
			.unwrap();
		assert_eq!(drawn.png, png);
		assert!(drawn.square, "asked for a square in the end");
		// No usage came with it: the price list says what a square costs.
		assert!((drawn.cost_usd.unwrap() - 0.01088).abs() < 1e-9);
	}

	#[tokio::test]
	async fn what_the_service_refuses_is_its_complaint() {
		let service = stand_in(|_, _| {
			(
				400,
				r#"{"error":{"message":"Your prompt was rejected.","type":"invalid_request_error"}}"#
					.to_string(),
			)
		});
		let refused = request(&local(), &service, "a teapot", "1024x1024")
			.await
			.err()
			.unwrap_or_default();
		assert_eq!(
			refused,
			Refused {
				status: 400,
				message: "Your prompt was rejected.".to_string()
			}
		);
	}

	#[tokio::test]
	async fn an_address_that_is_not_the_service_s_own_is_not_fetched() {
		for url in [
			"http://cdn.example.com/a.png",
			"https://127.0.0.1/a.png",
			"https://localhost/a.png",
			"file:///etc/passwd",
		] {
			let error = fetched(&local(), url).await.err().unwrap_or_default();
			assert!(error.message.contains("will not fetch"), "{url}: {error:?}");
		}
	}
}
