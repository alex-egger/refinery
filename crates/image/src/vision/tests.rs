use super::*;

use rig::message::{Image, ImageMediaType};

use refinery_base::base64::encode;
use refinery_tools::http::standin;

/// The first bytes of a PNG of `width` by `height`, which is where its size is kept.
fn png(width: u32, height: u32) -> Vec<u8> {
	let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
	bytes.extend_from_slice(&13u32.to_be_bytes());
	bytes.extend_from_slice(b"IHDR");
	bytes.extend_from_slice(&width.to_be_bytes());
	bytes.extend_from_slice(&height.to_be_bytes());
	bytes
}

/// A picture as a prompt carries it: a PNG whose first bytes are all there is of it.
fn picture() -> UserContent {
	UserContent::Image(Image {
		data: DocumentSourceKind::Base64(encode(&png(2, 3))),
		media_type: Some(ImageMediaType::PNG),
		detail: None,
		native: None,
	})
}

#[tokio::test]
async fn a_reading_is_one_post_and_its_text_and_counts_come_out_of_the_answer() {
	let answer = r#"{"choices":[{"message":{"role":"assistant","content":"A grey connector on a green board."}}],"usage":{"prompt_tokens":1200,"completion_tokens":34}}"#;
	let (base, seen) = standin::serve(vec![standin::route(
		"/v1/chat/completions",
		200,
		"application/json",
		answer,
	)]);
	let reading = ask(
		&format!("{base}/v1"),
		"served-vision",
		&picture(),
		Some(" what is on this board? "),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert_eq!(reading.text, "A grey connector on a green board.");
	assert_eq!(reading.prompt_tokens, 1200);
	assert_eq!(reading.completion_tokens, 34);
	let requests = seen
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	assert_eq!(requests.len(), 1, "{requests:?}");
	let sent = &requests[0];
	assert!(
		sent.starts_with("POST /v1/chat/completions HTTP/1.1 | "),
		"{sent}"
	);
	// The model id is the one the server said it serves, the picture goes as a data URL of
	// its own kind, and the question rides beside it.
	assert!(sent.contains(r#""model":"served-vision""#), "{sent}");
	assert!(
		sent.contains(&format!("data:image/png;base64,{}", encode(&png(2, 3)))),
		"{sent}"
	);
	assert!(
		sent.contains(r#""text":"what is on this board?""#),
		"{sent}"
	);
	assert!(sent.contains(r#""temperature":0"#), "{sent}");
	assert!(sent.contains(r#""max_tokens":300"#), "{sent}");
}

#[tokio::test]
async fn the_question_is_trimmed_and_one_is_asked_when_none_is_given() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/v1/chat/completions",
		200,
		"application/json",
		r#"{"choices":[{"message":{"content":"a desk"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#,
	)]);
	let base = format!("{base}/v1");
	ask(&base, "default", &picture(), None).await.unwrap();
	ask(&base, "default", &picture(), Some("   "))
		.await
		.unwrap();
	ask(
		&base,
		"default",
		&picture(),
		Some("  what is on this board?  "),
	)
	.await
	.unwrap();
	let requests = seen
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	assert_eq!(requests.len(), 3, "{requests:?}");
	// No question, and one of nothing but spaces, is the plain one.
	for sent in &requests[..2] {
		assert!(
			sent.contains(&format!(
				r#""text":"{}""#,
				"What is in this picture? Answer in a few short sentences."
			)),
			"{sent}"
		);
	}
	// A question with spaces around it goes as it is inside them.
	assert!(
		requests[2].contains(r#""text":"what is on this board?""#),
		"{}",
		requests[2]
	);
}

#[tokio::test]
async fn a_server_that_refuses_is_said_with_its_status_and_its_first_line() {
	let (base, _) = standin::serve(vec![standin::route(
		"/v1/chat/completions",
		500,
		"text/plain",
		"the model would not load\nsecond line\n",
	)]);
	let error = ask(&format!("{base}/v1"), "default", &picture(), None)
		.await
		.err()
		.map(|error| error.to_string())
		.unwrap_or_default();
	assert!(
		error.to_string().contains("the vision model answered 500"),
		"{error}"
	);
	assert!(
		error.to_string().contains("the model would not load"),
		"{error}"
	);
	assert!(!error.to_string().contains("second line"), "{error}");
}

#[tokio::test]
async fn a_body_that_is_not_the_answer_expected_is_said() {
	let picture = picture();
	// Not JSON at all: what it said instead is named.
	let (base, _) = standin::serve(vec![standin::route(
		"/v1/chat/completions",
		200,
		"text/plain",
		"not a reading at all",
	)]);
	let error = ask(&format!("{base}/v1"), "default", &picture, None)
		.await
		.err()
		.map(|error| error.to_string())
		.unwrap_or_default();
	assert!(
		error.to_string().contains("something this does not read"),
		"{error}"
	);
	assert!(
		error.to_string().contains("not a reading at all"),
		"{error}"
	);

	// JSON, but with no reading and no counts in it.
	for body in [
		r#"{"choices":[]}"#,
		r#"{"choices":[{"message":{"content":"a desk"}}]}"#,
		r#"{"choices":[{"message":{"content":"a desk"}}],"usage":{"prompt_tokens":1}}"#,
	] {
		let (base, _) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			200,
			"application/json",
			body,
		)]);
		let error = ask(&format!("{base}/v1"), "default", &picture, None)
			.await
			.err()
			.map(|error| error.to_string())
			.unwrap_or_default();
		assert!(
			error.to_string().contains("something this does not read"),
			"{body} said: {error}"
		);
	}
}

#[tokio::test]
async fn a_reading_of_nothing_but_spaces_is_refused_in_a_plain_sentence() {
	let (base, _) = standin::serve(vec![standin::route(
		"/v1/chat/completions",
		200,
		"application/json",
		r#"{"choices":[{"message":{"content":"   \n\t"}}],"usage":{"prompt_tokens":9,"completion_tokens":2}}"#,
	)]);
	let error = ask(&format!("{base}/v1"), "default", &picture(), None)
		.await
		.err()
		.map(|error| error.to_string())
		.unwrap_or_default();
	assert_eq!(error, "the vision model said nothing of the picture");
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_is_said() {
	// Port 0: no socket can listen on it. A port bound for its number and let go would be
	// lent, and in a parallel run another test's server can have taken it by the time this
	// one connects.
	let error = ask("http://127.0.0.1:0/v1", "default", &picture(), None)
		.await
		.err()
		.map(|error| error.to_string())
		.unwrap_or_default();
	assert!(error.to_string().contains("could not be asked"), "{error}");
}
