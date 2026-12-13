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
	refinery_base::install_tls_provider();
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
	let encoded = refinery_base::base64::encode(&png);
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
	let encoded = refinery_base::base64::encode(&png);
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
		let error = fetched(url).await.err().unwrap_or_default();
		assert!(error.message.contains("will not fetch"), "{url}: {error:?}");
	}
}
