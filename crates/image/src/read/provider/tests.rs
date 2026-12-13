use super::super::tests::{FAKE_KEY, chat_session};
use super::*;
use refinery_base::dotenv::Env;
use serde_json::Value;

#[test]
fn the_two_apis_get_the_shapes_they_ask_for() {
	let chat = chat_session("");
	let (address, headers, body) = request(&chat, "what is this?", "QkVBUkM=", "image/png");
	assert_eq!(address, "https://api.openai.com/v1/chat/completions");
	assert_eq!(
		headers,
		vec![("authorization", format!("Bearer {FAKE_KEY}"))]
	);
	assert_eq!(
		body["messages"][0]["content"][0],
		json!({"type": "text", "text": "what is this?"})
	);
	assert_eq!(
		body["messages"][0]["content"][1],
		json!({"type": "image_url", "image_url":
				{"url": "data:image/png;base64,QkVBUkM="}})
	);

	let anthropic = Session {
		shape: Shape::Messages,
		base_url: "https://proxy.example/anthropic/".to_string(),
		api_key: FAKE_KEY.to_string(),
		model: "claude-haiku-4-5".to_string(),
	};
	let (address, headers, body) =
		request(&anthropic, "what is this?", "QkVBUkM=", "image/jpeg");
	assert_eq!(address, "https://proxy.example/anthropic/v1/messages");
	assert_eq!(
		headers,
		vec![
			("x-api-key", FAKE_KEY.to_string()),
			("anthropic-version", "2023-06-01".to_string()),
		]
	);
	assert_eq!(body["max_tokens"], 1024);
	assert_eq!(
		body["messages"][0]["content"][1],
		json!({"type": "image", "source": {
				"type": "base64", "media_type": "image/jpeg", "data": "QkVBUkM="}})
	);
}

#[test]
fn an_answer_is_read_as_either_api_writes_it_and_its_spend_with_it() {
	let chat = said(
			Shape::Chat,
			&serde_json::from_str::<Value>(
				r#"{"choices":[{"message":{"content":"a teapot"}}],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14}}"#,
			)
			.unwrap(),
		);
	assert_eq!(chat.text, "a teapot");
	assert_eq!(
		spent(&chat_session(""), chat.usage),
		"one call of provider-model: 10 tokens in and 4 out, at the provider's price for \
			 the model"
	);
	let messages = said(
			Shape::Messages,
			&serde_json::from_str::<Value>(
				r#"{"content":[{"type":"text","text":"a teapot"},{"type":"text","text":"with a lid"}],"usage":{"input_tokens":12,"output_tokens":5}}"#,
			)
			.unwrap(),
		);
	assert_eq!(messages.text, "a teapot\nwith a lid");
	assert_eq!(
		spent(&chat_session(""), messages.usage),
		"one call of provider-model: 12 tokens in and 5 out, at the provider's price for \
			 the model"
	);
	// A model that says nothing and no count with it are said, not guessed.
	let empty = said(
		Shape::Chat,
		&serde_json::from_str::<Value>(r#"{"choices":[{"message":{"content":null}}]}"#)
			.unwrap(),
	);
	assert_eq!(empty.text, "");
	assert!(empty.usage.is_none());
	assert_eq!(
		spent(&chat_session(""), empty.usage),
		"one call of provider-model: the service sent no count of tokens, and what it \
			 costs is the provider's price for the model"
	);
}

#[test]
fn the_session_is_whatever_the_configuration_says_to_ask() {
	let openai = Env::from_toml_str(r#"personal = "sk-ok""#).unwrap();
	configure(&openai);
	let asked = session().unwrap();
	assert_eq!(asked.model, refinery_base::OPENAI_DEFAULT_MODEL);
	assert_eq!(asked.shape, Shape::Chat);
	assert_eq!(asked.base_url, "");

	let local = Env::from_toml_str("provider = \"local\"").unwrap();
	configure(&local);
	assert!(session().is_none(), "the local model is asked at the seam");
}
