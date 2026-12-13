//! Unit tests for slash-command parsing and context compaction.

use rig::message::{
	Message, ProviderCallId, ToolName, ToolResult, ToolResultContent, UserContent,
};

use super::{
	compaction::{
		compact_messages_safely, compact_messages_with_rollup_style, compact_to_token_target,
		is_clean_user_turn_start, parse_token_count,
	},
	model::switchable,
	parsing::{ParsedCommand, parse_slash_command},
	summary::preview_single_line,
};
use refinery_compaction::{CompactionConfig, CompactionMode, estimate_messages_tokens};

mod compaction_tests {
	use super::*;

	#[test]
	fn compaction_aligns_to_clean_user_turn_boundary() {
		let mut msgs = vec![
			Message::user("turn 1"),
			Message::assistant("calling tool"),
			Message::User {
				content: vec![UserContent::ToolResult(ToolResult {
					call: ProviderCallId::new("c1").unwrap().into(),
					name: ToolName::new("read_file").unwrap(),
					content: vec![ToolResultContent::text("ok")],
					is_error: false,
				})],
			},
			Message::assistant("done turn 1"),
			Message::user("turn 2"),
			Message::assistant("done turn 2"),
		];

		// Keeping ~4 messages would naively land at index 2 (an orphan ToolResult);
		// `compact_messages_safely` must advance to index 4 (`"turn 2"`).
		compact_messages_safely(&mut msgs, 4);
		// Drained 4 messages and prepended 1 structured context rollup message -> 3 messages total
		assert_eq!(msgs.len(), 3);
		assert!(is_clean_user_turn_start(&msgs[0]));
		if let Message::User { content } = &msgs[0]
			&& let UserContent::Text(t) = &content[0]
		{
			assert!(
				t.text
					.contains("[Context Rollup — 4 prior message(s) compacted")
			);
			assert!(t.text.contains("turn 1"));
		}
	}

	#[test]
	fn compaction_flattens_repeated_rollups_without_nesting() {
		let mut msgs = vec![
			Message::user("initial goal"),
			Message::assistant("working on goal"),
			Message::user("second directive"),
			Message::assistant("working on directive"),
		];

		// Pass 1: compact to keep 2 messages
		compact_messages_safely(&mut msgs, 2);
		assert_eq!(msgs.len(), 3); // 1 rollup + 2 messages
		if let Message::User { content } = &msgs[0]
			&& let UserContent::Text(t) = &content[0]
		{
			assert!(t.text.contains("[Context Rollup — 2 prior message(s)"));
			assert!(t.text.contains("initial goal"));
		}

		// Add another turn
		msgs.push(Message::user("third directive"));
		msgs.push(Message::assistant("working on third"));

		// Pass 2: compact again
		compact_messages_safely(&mut msgs, 2);
		assert_eq!(msgs.len(), 3); // 1 rollup + 2 messages
		if let Message::User { content } = &msgs[0]
			&& let UserContent::Text(t) = &content[0]
		{
			// Flat accumulation: 2 from previous rollup + 2 newly evicted = 4 prior messages
			assert!(t.text.contains("[Context Rollup — 4 prior message(s)"));
			assert!(t.text.contains("initial goal"));
			assert!(t.text.contains("second directive"));
			// Crucially: NO nested earlier history markers!
			assert!(!t.text.contains("• Earlier History Summary:"));
		}
	}

	#[test]
	fn preview_single_line_collapses_newlines_and_truncates() {
		assert_eq!(
			preview_single_line("  hello \n\n world  ", 50),
			"hello ↵ world"
		);
		assert_eq!(preview_single_line("abcdef", 4), "abcd…");
	}

	#[test]
	fn parse_token_count_accepts_human_friendly_suffixes() {
		assert_eq!(parse_token_count("8000"), Some(8_000));
		assert_eq!(parse_token_count("8_000"), Some(8_000));
		assert_eq!(parse_token_count("8k"), Some(8_000));
		assert_eq!(parse_token_count("8K"), Some(8_000));
		assert_eq!(parse_token_count("8kt"), Some(8_000));
		assert_eq!(parse_token_count("6000t"), Some(6_000));
		assert_eq!(parse_token_count("4.5k"), Some(4_500));
		assert_eq!(parse_token_count("12_000"), Some(12_000));
		assert_eq!(parse_token_count("not-a-number"), None);
		assert_eq!(parse_token_count("k"), None);
	}

	fn make_tool_call_msg(name: &str, args: serde_json::Value) -> Message {
		use rig::message::{AssistantContent, AssistantMessage, ToolCall, ToolFunction};
		Message::Assistant(AssistantMessage::new(vec![AssistantContent::ToolCall(
			ToolCall::from_wire(
				"call_1",
				ToolFunction::new(ToolName::new(name).unwrap(), args),
			),
		)]))
	}

	#[test]
	fn compact_rollup_caps_requests_files_and_subtasks() {
		let mut msgs = Vec::new();
		for i in 0..6 {
			msgs.push(Message::user(format!("request {i}: {}", "x".repeat(90))));
		}

		let tasks: Vec<String> = (0..5)
			.map(|i| format!("subtask {i}: {}", "s".repeat(90)))
			.chain(std::iter::once(format!(
				"single delegated task: {}",
				"d".repeat(90)
			)))
			.collect();
		msgs.push(make_tool_call_msg(
			"delegate_task",
			serde_json::json!({ "tasks": tasks }),
		));
		for i in 0..10 {
			msgs.push(make_tool_call_msg(
				"write_file",
				serde_json::json!({ "file": format!("src/file_{i}.rs") }),
			));
		}
		msgs.push(Message::user("final directive"));

		compact_messages_with_rollup_style(&mut msgs, 1, true);
		let Message::User { content } = &msgs[0] else {
			panic!("expected a rollup user message");
		};
		let UserContent::Text(text) = &content[0] else {
			panic!("expected rollup text");
		};
		let text = text.text.as_str();

		let requests = text
			.split("• Compacted User Requests:\n")
			.nth(1)
			.unwrap()
			.split("• Workspace Files Modified:")
			.next()
			.unwrap();
		assert_eq!(
			requests
				.lines()
				.filter(|l| l.trim_start().starts_with("- "))
				.count(),
			5
		);
		assert!(requests.contains("... (2 intermediate requests)"));
		assert!(!text.contains(&"x".repeat(90)));

		assert!(text.contains("• Workspace Files Modified:"));
		assert_eq!(
			text.split("• Workspace Files Modified:\n")
				.nth(1)
				.unwrap()
				.split("• Delegated Subtasks Completed:")
				.next()
				.unwrap()
				.lines()
				.filter(|l| l.trim_start().starts_with("- "))
				.count(),
			9
		);
		assert!(text.contains("... (+2 more files)"));

		let subtasks = text
			.split("• Delegated Subtasks Completed:\n")
			.nth(1)
			.unwrap();
		assert_eq!(
			subtasks
				.lines()
				.take_while(|l| !l.starts_with("• "))
				.filter(|l| l.trim_start().starts_with("- "))
				.count(),
			4
		);
		assert!(subtasks.contains("... (+3 more subtasks)"));
		assert!(!text.contains(&"s".repeat(90)));
	}

	#[test]
	fn compact_to_token_target_meets_budget_and_boundary() {
		let mut msgs = Vec::new();
		for i in 0..6 {
			msgs.push(Message::user(format!("q{i}")));
			msgs.push(Message::assistant("working"));
			msgs.push(Message::User {
				content: vec![UserContent::ToolResult(ToolResult {
					call: ProviderCallId::new(format!("c{i}")).unwrap().into(),
					name: ToolName::new("read_file").unwrap(),
					content: vec![ToolResultContent::text("z".repeat(3_000))],
					is_error: false,
				})],
			});
		}
		msgs.push(Message::user("final directive"));

		let before = estimate_messages_tokens(&msgs);
		let budget = 60;
		let stats = compact_to_token_target(
			&mut msgs,
			budget,
			&CompactionConfig::for_mode(CompactionMode::Balanced),
		);
		let after = estimate_messages_tokens(&msgs);
		assert!(before > budget * 4, "before={before}, after={after}");
		assert!(after <= budget, "before={before}, after={after}");
		assert!(stats.estimated_tokens_saved > 0);
		assert!(msgs.last().is_some_and(is_clean_user_turn_start));
	}
}

mod parsing_tests {
	use super::*;

	#[test]
	fn parses_all_slash_commands_accurately() {
		assert_eq!(parse_slash_command("/q"), ParsedCommand::Quit);
		assert_eq!(parse_slash_command("/quit"), ParsedCommand::Quit);
		assert_eq!(parse_slash_command("/exit"), ParsedCommand::Quit);
		assert_eq!(parse_slash_command("/h"), ParsedCommand::Help);
		assert_eq!(parse_slash_command("/?"), ParsedCommand::Help);
		assert_eq!(parse_slash_command("/m glm"), ParsedCommand::Model("glm"));
		assert_eq!(parse_slash_command("/models"), ParsedCommand::Models(""));
		assert_eq!(
			parse_slash_command("/models install lfm2.5-vl-450m"),
			ParsedCommand::Models("install lfm2.5-vl-450m")
		);
		assert_eq!(
			parse_slash_command("/models remove sd-turbo"),
			ParsedCommand::Models("remove sd-turbo")
		);
		assert_eq!(
			parse_slash_command("/v verbose"),
			ParsedCommand::Verbosity("verbose")
		);
		assert_eq!(parse_slash_command("/tools"), ParsedCommand::Tools);
		assert_eq!(parse_slash_command("/status"), ParsedCommand::Status);
		assert_eq!(parse_slash_command("/s raw"), ParsedCommand::History("raw"));
		assert_eq!(parse_slash_command("/c"), ParsedCommand::Compact(""));
		assert_eq!(
			parse_slash_command("/compact ultra"),
			ParsedCommand::Compact("ultra")
		);
		assert_eq!(parse_slash_command("/c 4k"), ParsedCommand::Compact("4k"));
		assert_eq!(
			parse_slash_command("/c set keep 8"),
			ParsedCommand::Compact("set keep 8")
		);
		assert_eq!(parse_slash_command("/prune"), ParsedCommand::Prune(""));
		assert_eq!(parse_slash_command("/prune 0"), ParsedCommand::Prune("0"));
		assert_eq!(
			parse_slash_command("/prune ultra"),
			ParsedCommand::Prune("ultra")
		);
		assert_eq!(parse_slash_command("/context"), ParsedCommand::Context);
		assert_eq!(parse_slash_command("/tokens"), ParsedCommand::Context);
		assert_eq!(parse_slash_command("/clear"), ParsedCommand::Clear);
		assert_eq!(
			parse_slash_command("/undo my_cp"),
			ParsedCommand::Undo("my_cp")
		);
		assert_eq!(
			parse_slash_command("/checkpoint save initial"),
			ParsedCommand::Checkpoint("save initial")
		);
		assert_eq!(
			parse_slash_command("/diff stat"),
			ParsedCommand::Diff("stat")
		);
		assert_eq!(
			parse_slash_command("/verify clippy"),
			ParsedCommand::Verify("clippy")
		);
		assert_eq!(
			parse_slash_command("/steer prioritize tests"),
			ParsedCommand::Steer("prioritize tests")
		);
		assert_eq!(parse_slash_command("/build"), ParsedCommand::Build(""));
		assert_eq!(
			parse_slash_command("/build add clap"),
			ParsedCommand::Build("add clap")
		);
		assert_eq!(
			parse_slash_command("/build off"),
			ParsedCommand::Build("off")
		);
		assert_eq!(parse_slash_command("/design"), ParsedCommand::Design(""));
		assert_eq!(
			parse_slash_command("/design how should the ledger be keyed?"),
			ParsedCommand::Design("how should the ledger be keyed?")
		);
		assert_eq!(parse_slash_command("/tasks"), ParsedCommand::Tasks(""));
		assert_eq!(parse_slash_command("/sources"), ParsedCommand::Sources(""));
		assert_eq!(
			parse_slash_command("/sources check report.md"),
			ParsedCommand::Sources("check report.md")
		);
		assert_eq!(parse_slash_command("/ach"), ParsedCommand::Ach(""));
		assert_eq!(
			parse_slash_command("/ach rate 3 2 1 -2 last week's tracks"),
			ParsedCommand::Ach("rate 3 2 1 -2 last week's tracks")
		);
		assert_eq!(parse_slash_command("/watch"), ParsedCommand::Watch(""));
		assert_eq!(
			parse_slash_command("/watch run"),
			ParsedCommand::Watch("run")
		);
		assert_eq!(
			parse_slash_command("/watch run coastguard"),
			ParsedCommand::Watch("run coastguard")
		);
		assert_eq!(parse_slash_command("/dossier"), ParsedCommand::Dossier(""));
		assert_eq!(
			parse_slash_command("/dossier Ada Kernel"),
			ParsedCommand::Dossier("Ada Kernel")
		);
		assert_eq!(
			parse_slash_command("/dossier export report.md Ada Kernel"),
			ParsedCommand::Dossier("export report.md Ada Kernel")
		);
		assert_eq!(parse_slash_command("/redteam"), ParsedCommand::Redteam(""));
		assert_eq!(
			parse_slash_command("/redteam docs/plan.md"),
			ParsedCommand::Redteam("docs/plan.md")
		);
		assert_eq!(parse_slash_command("/decide"), ParsedCommand::Decide(""));
		assert_eq!(
			parse_slash_command("/decide build the fixture, or buy one?"),
			ParsedCommand::Decide("build the fixture, or buy one?")
		);
		assert_eq!(parse_slash_command("/audit"), ParsedCommand::Audit(""));
		assert_eq!(
			parse_slash_command("/audit listeners persistence"),
			ParsedCommand::Audit("listeners persistence")
		);
		assert_eq!(
			parse_slash_command("/kill-chain"),
			ParsedCommand::KillChain("")
		);
		assert_eq!(
			parse_slash_command("/kill-chain how long does find take?"),
			ParsedCommand::KillChain("how long does find take?")
		);
		assert_eq!(
			parse_slash_command("/killchain off"),
			ParsedCommand::KillChain("off")
		);
		assert_eq!(
			parse_slash_command("/build-chain"),
			ParsedCommand::BuildChain("")
		);
		assert_eq!(
			parse_slash_command("/buildchain where did the line freeze?"),
			ParsedCommand::BuildChain("where did the line freeze?")
		);
		assert_eq!(
			parse_slash_command("/build-chain off"),
			ParsedCommand::BuildChain("off")
		);
		assert_eq!(
			parse_slash_command("/wargame strait"),
			ParsedCommand::Wargame("strait")
		);
		assert_eq!(
			parse_slash_command("/wargame scenarios/my-strait.toml"),
			ParsedCommand::Wargame("scenarios/my-strait.toml")
		);
		assert_eq!(parse_slash_command("/game"), ParsedCommand::Game(""));
		assert_eq!(
			parse_slash_command("/game auto"),
			ParsedCommand::Game("auto")
		);
		assert_eq!(
			parse_slash_command("/game export wargames/the-log.md"),
			ParsedCommand::Game("export wargames/the-log.md")
		);
		assert_eq!(
			parse_slash_command("/tasks cancel 3"),
			ParsedCommand::Tasks("cancel 3")
		);
		assert_eq!(
			parse_slash_command("/tasks steer 5 focus on cargo"),
			ParsedCommand::Tasks("steer 5 focus on cargo")
		);
		assert_eq!(
			parse_slash_command("/tasks result 5"),
			ParsedCommand::Tasks("result 5")
		);
		assert_eq!(
			parse_slash_command("/tasks show 5"),
			ParsedCommand::Tasks("show 5")
		);
		assert_eq!(parse_slash_command("/queue"), ParsedCommand::Queue(""));
		assert_eq!(
			parse_slash_command("/queue drop 2"),
			ParsedCommand::Queue("drop 2")
		);
		assert_eq!(
			parse_slash_command("/queue clear"),
			ParsedCommand::Queue("clear")
		);
		assert_eq!(
			parse_slash_command("/queue edit"),
			ParsedCommand::Queue("edit")
		);
		assert_eq!(parse_slash_command("/budget"), ParsedCommand::Budget(""));
		assert_eq!(
			parse_slash_command("/perms allow reads"),
			ParsedCommand::Permissions("allow reads")
		);
		assert_eq!(
			parse_slash_command("/budget turns 400"),
			ParsedCommand::Budget("turns 400")
		);
		assert_eq!(
			parse_slash_command("/limits cost $10"),
			ParsedCommand::Budget("cost $10")
		);

		assert_eq!(
			parse_slash_command("/unknown"),
			ParsedCommand::Unknown("/unknown")
		);
	}

	#[test]
	fn parses_mcp_discovery_command() {
		assert_eq!(
			parse_slash_command("/mcp discover ddgs"),
			ParsedCommand::Mcp("discover ddgs")
		);
		assert_eq!(parse_slash_command("/mcp"), ParsedCommand::Mcp(""));
	}

	#[test]
	fn model_suggestions_follow_the_provider() {
		// The presets are OpenRouter IDs, so they are only suggested on a compatible endpoint.
		assert!(switchable(refinery_base::dotenv::Provider::Compatible).contains("kimi"));
		let openai = switchable(refinery_base::dotenv::Provider::OpenAi);
		assert!(openai.starts_with(refinery_base::OPENAI_DEFAULT_MODEL));
		let anthropic = switchable(refinery_base::dotenv::Provider::Anthropic);
		assert!(anthropic.starts_with(refinery_base::ANTHROPIC_DEFAULT_MODEL));
		assert!(!openai.contains("kimi") && !anthropic.contains("kimi"));
	}
}
