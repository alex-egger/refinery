use std::sync::Arc;
use std::time::Duration;

use rig::message::{
	AssistantContent, AssistantMessage, Audio, DocumentContent, Image, Message,
	ProviderCallId, ToolName, UserContent, Video,
};
use sqlx::SqlitePool;

use super::*;
use refinery_tui::Verbosity;

/// A tab whose history is `messages`.
fn tab(messages: Vec<Message>) -> SessionState {
	let mut state = SessionState::new(1, "why the gate is red", Verbosity::default());
	state.messages = messages;
	state
}

/// One turn of the model's, made of `content`: the type cannot be written as a literal from
/// another crate.
fn turn(content: Vec<AssistantContent>) -> Message {
	let mut turn = AssistantMessage::default();
	turn.content = content;
	Message::Assistant(turn)
}

/// The file with one test's tables in it, installed for this test alone.
fn file(pool: SqlitePool) -> std::sync::MutexGuard<'static, ()> {
	let turn = refinery_memory::TAKEN
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	refinery_memory::install_for_tests(Arc::new(Store::on(pool, "/work/app")));
	turn
}

#[test]
fn a_history_is_kept_as_text_with_a_line_where_its_media_stood() {
	let state = tab(vec![
		Message::user("what is in these?"),
		Message::User {
			content: vec![
				UserContent::text("and these?"),
				UserContent::Image(Image::default()),
				UserContent::Audio(Audio::default()),
				UserContent::Video(Video::default()),
				UserContent::Document(DocumentContent::default()),
			],
		},
		turn(vec![
			AssistantContent::text("a chart"),
			AssistantContent::Image(Image::default()),
		]),
		Message::system("the system's words"),
	]);
	let kept = kept(&state).unwrap();
	let back: Vec<Message> = serde_json::from_str(&kept.messages).unwrap();

	let Message::User { content } = &back[1] else {
		panic!("the second message is the user's");
	};
	let said: Vec<&str> = content
		.iter()
		.map(|part| match part {
			UserContent::Text(text) => text.text(),
			other => panic!("a line stands in for the media, not {other:?}"),
		})
		.collect();
	assert_eq!(said, ["and these?", PICTURE, SOUND, FILM, DOCUMENT]);

	let Message::Assistant(turn) = &back[2] else {
		panic!("the third message is the model's");
	};
	assert_eq!(turn.content.len(), 2);
	assert_eq!(turn.content[1], AssistantContent::text(DRAWN));
	// What was said is said again, and what the system was told is left as it was.
	assert_eq!(back[0], Message::user("what is in these?"));
	assert_eq!(back[3], Message::system("the system's words"));
}

#[test]
fn a_key_that_came_back_in_what_was_said_is_not_kept() {
	let _turn = refinery_base::keys::TAKEN
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	refinery_base::keys::reset_for_tests();
	refinery_base::keys::set_for_tests(
		serde_json::from_str(r#"{"tavily":"tvly-abcdefghijklmnop"}"#).unwrap(),
	);
	let mut state = tab(vec![
		Message::user("why does tvly-abcdefghijklmnop fail?"),
		Message::assistant("it was refused: tvly-abcdefghijklmnop"),
		Message::tool_result(
			ProviderCallId::new("call-1").unwrap().into(),
			ToolName::new("web_search").unwrap(),
			"401, tvly-abcdefghijklmnop",
		),
	]);
	state.title = "tvly-abcdefghijklmnop".to_string();

	let kept = kept(&state).unwrap();
	assert_eq!(kept.title, "[key]");
	// In the prompt, in the answer and in the tool's result.
	assert_eq!(kept.messages.matches("[key]").count(), 3);
	assert!(!kept.messages.contains("tvly-"));
	refinery_base::keys::reset_for_tests();
}

#[test]
fn nothing_is_kept_of_a_tab_that_has_said_nothing() {
	assert!(kept(&tab(Vec::new())).is_none());
}

#[test]
fn a_turn_is_a_prompt_and_not_a_tool_s_result() {
	let call = ProviderCallId::new("call-1").unwrap().into();
	let read = ToolName::new("read_file").unwrap();
	let messages = vec![
		Message::user("first"),
		Message::assistant("working"),
		Message::tool_result(call, read, "the file"),
		Message::user("second"),
	];
	assert_eq!(turns(&messages), 2);
}

#[test]
fn the_mode_is_kept_by_its_name_and_read_back_by_it() {
	let mut state = tab(vec![Message::user("make it"), Message::assistant("done")]);
	state.mode = Some(Mode::Design);
	assert_eq!(kept(&state).unwrap().mode, "design");
	state.mode = None;
	assert_eq!(kept(&state).unwrap().mode, "");

	assert_eq!(mode_of("build"), Some(Mode::Build));
	assert_eq!(mode_of("design"), Some(Mode::Design));
	assert_eq!(mode_of("plan"), None);
}

#[test]
fn nothing_is_asked_of_a_closed_file() {
	let state = tab(vec![Message::user("first")]);
	let conversation = Conversation::new();
	save(&state);
	save(&state);
	let progress = conversation.0.lock();
	assert_eq!(progress.revision, 0);
	assert!(progress.pending.is_none());
}

#[sqlx::test(migrations = "../memory/migrations")]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to the one installed file"
)]
async fn a_tab_s_conversation_is_written_after_each_turn_and_read_back_whole(
	pool: SqlitePool,
) {
	let _turn = file(pool);

	let mut state = tab(vec![Message::user("why is the gate red?")]);
	state.session_tokens = 512;
	state.session_cost = 0.002;
	save(&state);
	state
		.messages
		.push(Message::assistant("rsdk-v1 fails the lint."));
	state.session_tokens += 256;
	save(&state);
	flush(std::slice::from_ref(&state), Duration::from_secs(5)).await;
	assert!(!state.conversation.busy());

	let store = refinery_memory::open_store().unwrap();
	let listed = store.conversations(10).await.unwrap();
	assert_eq!(
		listed.len(),
		1,
		"two writes of one conversation are one row"
	);
	let read = store.conversation(listed[0].id).await.unwrap().unwrap();
	assert_eq!((read.revision, read.turns, read.tokens), (2, 1, 768));
	assert_eq!(read.title, "why the gate is red");
	let back: Vec<Message> = serde_json::from_str(&read.messages).unwrap();
	assert_eq!(back, state.messages);

	// A tab that takes the conversation up again writes on where it left off.
	let mut again = tab(back);
	again.conversation = Conversation::resumed(read.id, read.revision);
	again.session_tokens = read.tokens as u64;
	again.messages.push(Message::user("fix it"));
	save(&again);
	flush(std::slice::from_ref(&again), Duration::from_secs(5)).await;
	let listed = store.conversations(10).await.unwrap();
	assert_eq!(listed.len(), 1);
	assert_eq!((listed[0].turns, listed[0].tokens), (2, 768));
	refinery_memory::reset_for_tests();
}

#[sqlx::test(migrations = "../memory/migrations")]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to the one installed file"
)]
async fn starting_over_writes_a_new_conversation_and_leaves_the_old_one(pool: SqlitePool) {
	let _turn = file(pool);

	let mut state = tab(vec![Message::user("first"), Message::assistant("one")]);
	save(&state);
	flush(std::slice::from_ref(&state), Duration::from_secs(5)).await;

	state.conversation.start_over();
	state.messages = vec![Message::user("second"), Message::assistant("two")];
	save(&state);
	flush(std::slice::from_ref(&state), Duration::from_secs(5)).await;

	let store = refinery_memory::open_store().unwrap();
	let listed = store.conversations(10).await.unwrap();
	assert_eq!(listed.len(), 2);
	let old = store.conversation(listed[1].id).await.unwrap().unwrap();
	let new = store.conversation(listed[0].id).await.unwrap().unwrap();
	assert!(old.messages.contains("first") && !old.messages.contains("second"));
	assert!(new.messages.contains("second") && !new.messages.contains("first"));
	refinery_memory::reset_for_tests();
}

#[sqlx::test(migrations = "../memory/migrations")]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to the one installed file"
)]
async fn a_forgotten_conversation_is_not_written_to_again(pool: SqlitePool) {
	let _turn = file(pool);

	let mut state = tab(vec![Message::user("first"), Message::assistant("one")]);
	save(&state);
	flush(std::slice::from_ref(&state), Duration::from_secs(5)).await;
	let store = refinery_memory::open_store().unwrap();
	let id = store.conversations(10).await.unwrap()[0].id;

	assert!(store.forget_conversation(id).await.unwrap());
	state.conversation.forgotten(id);
	state.messages.push(Message::user("more"));
	save(&state);
	flush(std::slice::from_ref(&state), Duration::from_secs(1)).await;
	assert!(store.conversations(10).await.unwrap().is_empty());
	refinery_memory::reset_for_tests();
}

#[test]
fn the_provider_s_key_that_came_back_in_what_was_said_is_not_kept_either() {
	let _turn = refinery_base::keys::TAKEN
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	refinery_base::keys::reset_for_tests();
	refinery_base::keys::set_provider_key_for_tests("sk-provider-000000007");
	// The key the provider says back comes in a tool's result, as a `shell` call's `env` dump
	// or a 401 body that echoes the header would carry it.
	let mut state = tab(vec![
		Message::user("what is in the environment?"),
		Message::tool_result(
			ProviderCallId::new("call-1").unwrap().into(),
			ToolName::new("shell").unwrap(),
			"OPENAI_API_KEY=sk-provider-000000007\nHOME=/home/seneca",
		),
		Message::assistant("the key sk-provider-000000007 is set"),
	]);

	let first = kept(&state).unwrap();
	assert!(
		!first.messages.contains("sk-provider-"),
		"{}",
		first.messages
	);
	assert_eq!(first.messages.matches("[key]").count(), 2);
	// The title is redacted from the same set.
	state.title = "sk-provider-000000007".to_string();
	let kept = kept(&state).unwrap();
	assert_eq!(kept.title, "[key]");
	refinery_base::keys::reset_for_tests();
}
