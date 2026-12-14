use super::*;

use crate::roles::OrchestratorMode;

#[test]
fn parses_git_native_swarm_startup_configuration() {
	let env = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"

			[swarm]
			mode = "mayor"
			max_depth = 3
			auto_worktree = true
			auto_refinery = true
			witness_enabled = true
			"#,
	)
	.unwrap();
	assert_eq!(env.swarm.mode, OrchestratorMode::Mayor);
	assert_eq!(env.swarm.max_depth, 3);
	assert!(env.swarm.auto_worktree);
	assert!(env.swarm.auto_refinery);
}

#[test]
fn parses_case_insensitive_keys_and_optional_typed_preferences() {
	let src = r#"
			# Provider configuration
			PERSONAL = "sk-test-123" # inline comment
			Or_Url = 'https://openrouter.ai/api/v1'
			MODEL = "kimi"
			VERBOSITY = "compact"
		"#;

	let env = Env::from_toml_str(src).unwrap();
	assert_eq!(env.api_key, "sk-test-123");
	assert_eq!(env.base_url, "https://openrouter.ai/api/v1");
	assert_eq!(env.provider, Provider::Compatible);
	assert_eq!(env.model, ModelSpec::Kimi);
	assert_eq!(env.verbosity, Verbosity::Compact);
}

#[test]
fn a_key_without_an_address_is_openai_unless_anthropic_signed_it() {
	let openai = Env::from_toml_str(r#"personal = "sk-ok""#).unwrap();
	assert_eq!(openai.provider, Provider::OpenAi);
	assert_eq!(openai.base_url, "");

	let anthropic = Env::from_toml_str(r#"personal = "sk-ant-ok""#).unwrap();
	assert_eq!(anthropic.provider, Provider::Anthropic);
	assert_eq!(anthropic.model, Provider::Anthropic.default_model());

	let named = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			provider = "anthropic"
			"#,
	)
	.unwrap();
	assert_eq!(named.provider, Provider::Anthropic);

	let nameless = Env::from_toml_str(r#"personal = "sk-ok""#).unwrap();
	assert_eq!(nameless.model, Provider::OpenAi.default_model());

	assert!(Env::from_toml_str("personal = \"sk-ok\"\nprovider = \"compatible\"").is_err());
}

#[test]
fn defaults_model_and_verbosity_when_omitted_and_rejects_empty_keys() {
	let minimal = r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
		"#;
	let env = Env::from_toml_str(minimal).unwrap();
	assert_eq!(env.model, ModelSpec::Kimi);
	assert_eq!(env.verbosity, Verbosity::Verbose);

	assert!(Env::from_toml_str(r#"personal = """#).is_err());
}

#[test]
fn parses_budget_table_and_top_level_max_turns_override() {
	let src = r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			max_turns = 450

			[budget]
			subagent_max_turns = 200
			subagent_max_tokens = 225000
			subagent_max_cost_usd = 0.75
			max_turn_tokens = 300000
			max_session_cost_usd = 15.0
		"#;
	let env = Env::from_toml_str(src).unwrap();
	assert_eq!(env.budget.max_turns, 450);
	assert_eq!(env.budget.subagent_max_turns, 200);
	assert_eq!(env.budget.subagent_max_tokens, Some(225_000));
	assert_eq!(env.budget.subagent_max_cost_usd, Some(0.75));
	assert_eq!(env.budget.max_turn_tokens, Some(300_000));
	assert_eq!(env.budget.max_session_cost_usd, Some(15.0));
}

#[test]
fn supports_custom_and_empty_mcp_servers_override() {
	let default_env = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			"#,
	)
	.unwrap();
	assert_eq!(default_env.effective_mcp_servers(), DEFAULT_MCP_SERVERS);

	let disabled_env = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			mcp_servers = []
			"#,
	)
	.unwrap();
	assert!(disabled_env.effective_mcp_servers().is_empty());

	let custom_env = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"

			[[mcp_servers]]
			name = "git"
			command = "uvx mcp-server-git"
			"#,
	)
	.unwrap();
	assert_eq!(custom_env.effective_mcp_servers().len(), 1);
	assert_eq!(custom_env.effective_mcp_servers()[0].name, "git");
}

#[test]
fn keys_are_named_and_never_printed() {
	let base = "personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"";
	assert_eq!(
		Env::from_toml_str(base).unwrap().keys,
		Keys::default(),
		"none is set unless the file names one"
	);
	let env = Env::from_toml_str(&format!(
			"{base}\n\n[keys]\nbrave = \"  BSAsecret0123456789  \"\ntavily = \"   \"\nsam_gov = \"GSsecret9876543210\""
		))
		.unwrap();
	assert_eq!(env.keys.get("brave"), Some("BSAsecret0123456789"));
	assert_eq!(env.keys.get("tavily"), None, "nothing in it is none");
	assert_eq!(env.keys.named(), vec!["brave", "sam_gov"]);
	let shown = format!("{env:?}");
	for secret in ["BSAsecret0123456789", "GSsecret9876543210"] {
		assert!(!shown.contains(secret), "{secret} was printed: {shown}");
	}
	assert!(
		shown.contains("Keys { set: [\"brave\", \"sam_gov\"] }"),
		"{shown}"
	);
}

#[test]
fn an_image_model_is_named_or_left_to_the_provider() {
	let base = "personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"";
	assert_eq!(Env::from_toml_str(base).unwrap().image_model, None);
	assert_eq!(
		Env::from_toml_str(&format!("{base}\nimage_model = \"some-image-model\""))
			.unwrap()
			.image_model
			.as_deref(),
		Some("some-image-model")
	);
}

#[test]
fn the_watch_tick_is_fifteen_minutes_until_the_file_says_otherwise() {
	let base = "personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"";
	assert_eq!(Env::from_toml_str(base).unwrap().watch.interval_minutes, 15);
	let off = Env::from_toml_str(&format!("{base}\n\n[watch]\ninterval_minutes = 0")).unwrap();
	assert_eq!(off.watch.interval_minutes, 0, "zero turns the tick off");
	let slow =
		Env::from_toml_str(&format!("{base}\n\n[watch]\ninterval_minutes = 90")).unwrap();
	assert_eq!(slow.watch.interval_minutes, 90);
}

#[test]
fn a_role_model_names_a_role_and_a_model_that_exist_or_the_file_is_refused() {
	let base = "personal = \"sk-ok\"\n\n[swarm.role_models]\nosint = \"cheap\"";
	let read = Env::from_toml_str(base).unwrap();
	assert_eq!(read.swarm.role_models.get("osint"), Some(&ModelSpec::Cheap));

	let error =
		Env::from_toml_str("personal = \"sk-ok\"\n\n[swarm.role_models]\nosintt = \"cheap\"")
			.unwrap_err();
	assert!(
		error.to_string().contains("unknown subagent role `osintt`"),
		"{error}"
	);

	let error =
		Env::from_toml_str("personal = \"sk-ok\"\n\n[swarm.role_models]\nosint = \"flash\"")
			.unwrap_err();
	assert!(error.to_string().contains("was removed"), "{error}");
}

#[test]
fn a_model_has_ten_minutes_to_reply_until_the_file_says_otherwise() {
	let base = "personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"";
	let ten_minutes = std::time::Duration::from_secs(600);
	assert_eq!(
		Env::from_toml_str(base).unwrap().reply_limit(),
		Some(ten_minutes)
	);
	let given = Env::from_toml_str(&format!("{base}\nreply_timeout = 45")).unwrap();
	assert_eq!(
		given.reply_limit(),
		Some(std::time::Duration::from_secs(45))
	);
	let patient = Env::from_toml_str(&format!("{base}\nreply_timeout = 0")).unwrap();
	assert_eq!(
		patient.reply_limit(),
		None,
		"zero waits as long as it takes"
	);
}

#[test]
fn local_needs_no_key_and_names_the_local_model() {
	let env = Env::from_toml_str("provider = \"local\"").unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.model, ModelSpec::Local);
	assert!(env.api_key.is_empty());
	// `liquid` is accepted as a plainer word for it.
	assert_eq!(
		Env::from_toml_str("provider = \"liquid\"")
			.unwrap()
			.provider,
		Provider::Local
	);

	// The other providers still want a key.
	assert!(Env::from_toml_str("provider = \"openai\"").is_err());
}

#[test]
fn compaction_defaults_to_balanced_mode() {
	let env = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			"#,
	)
	.unwrap();
	assert_eq!(env.compaction_mode, None);
	assert_eq!(env.compaction.mode, CompactionMode::Balanced);
	assert_eq!(env.compaction, CompactionConfig::default());
}

#[test]
fn compaction_string_shorthand_accepts_canonical_names_and_aliases() {
	let ultra = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			compaction = "ultra"
			"#,
	)
	.unwrap();
	assert_eq!(ultra.compaction.mode, CompactionMode::Ultra);
	assert_eq!(
		ultra.compaction,
		CompactionConfig::for_mode(CompactionMode::Ultra)
	);

	let aggressive = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			COMPACTION = "agg"
			"#,
	)
	.unwrap();
	assert_eq!(aggressive.compaction.mode, CompactionMode::Aggressive);
	assert_eq!(
		aggressive.compaction,
		CompactionConfig::for_mode(CompactionMode::Aggressive)
	);
}

#[test]
fn compaction_table_supports_mode_and_partial_field_overrides() {
	let env = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"

			[compaction]
			mode = "aggressive"
			keep_messages = 8
			auto_compact_tokens = 14000
			"#,
	)
	.unwrap();
	let preset = CompactionConfig::for_mode(CompactionMode::Aggressive);
	assert_eq!(env.compaction.mode, CompactionMode::Aggressive);
	assert_eq!(env.compaction.keep_messages, 8);
	assert_eq!(env.compaction.auto_compact_tokens, 14_000);
	assert_eq!(env.compaction.auto_prune_tokens, preset.auto_prune_tokens);
	assert_eq!(
		env.compaction.intra_turn_prune_tokens,
		preset.intra_turn_prune_tokens
	);
	assert!(env.compaction.compact_rollup);
}

#[test]
fn top_level_compaction_mode_overrides_table_mode_and_applies_to_shorthand() {
	let env = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			compaction_mode = "ultra"

			[compaction]
			mode = "balanced"
			keep_messages = 12
			"#,
	)
	.unwrap();
	assert_eq!(env.compaction.mode, CompactionMode::Ultra);
	assert_eq!(env.compaction.keep_messages, 12);

	let shorthand = Env::from_toml_str(
		r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			compaction_mode = "agg"
			"#,
	)
	.unwrap();
	assert_eq!(
		shorthand.compaction,
		CompactionConfig::for_mode(CompactionMode::Aggressive)
	);
}

#[test]
fn mcp_is_off_at_launch_unless_asked_for() {
	let base = [
		r#"personal = "sk-test""#,
		r#"or_url = "https://openrouter.ai/api/v1""#,
	]
	.join("\n");
	// Nothing is spawned at launch by default; the servers wait for `/mcp on`.
	let lazy = Env::from_toml_str(&base).unwrap();
	assert!(lazy.mcp.lazy);
	assert_eq!(lazy.effective_mcp_servers(), DEFAULT_MCP_SERVERS);
	// `[mcp] lazy = false` is how a launch gets them back.
	let eager =
		Env::from_toml_str(&[base.as_str(), "[mcp]", "lazy = false"].join("\n")).unwrap();
	assert!(!eager.mcp.lazy);
}

#[test]
fn parses_disabled_servers_env_vars_and_defaults() {
	let src = r#"
			personal = "sk-test"
			or_url = "https://example.test/v1"

			[[mcp_servers]]
			name = "enabled"
			command = "mcp-enabled --flag"

			[mcp_servers.env]
			API_TOKEN = "secret-123"
			REGION = "eu-west"

			[[mcp_servers]]
			name = "off"
			command = "mcp-off"
			disabled = true
		"#;
	let env = Env::from_toml_str(src).unwrap();
	let servers = env.effective_mcp_servers();
	assert_eq!(servers.len(), 2);
	assert_eq!(servers[0].name, "enabled");
	assert_eq!(servers[0].command, "mcp-enabled --flag");
	assert!(!servers[0].disabled);
	assert_eq!(
		servers[0].env.get("API_TOKEN").map(String::as_str),
		Some("secret-123")
	);
	assert_eq!(
		servers[0].env.get("REGION").map(String::as_str),
		Some("eu-west")
	);
	assert!(servers[1].disabled);
	assert!(servers[1].env.is_empty());

	let defaults = Env::from_toml_str(
		r#"
			personal = "sk-test"
			or_url = "https://example.test/v1"
			"#,
	)
	.unwrap();
	assert_eq!(defaults.effective_mcp_servers(), DEFAULT_MCP_SERVERS);
	assert!(
		defaults
			.effective_mcp_servers()
			.iter()
			.all(|s| !s.disabled && s.env.is_empty())
	);

	let disabled_all = Env::from_toml_str(
		r#"
			personal = "sk-test"
			or_url = "https://example.test/v1"
			mcp_servers = []
			"#,
	)
	.unwrap();
	assert!(disabled_all.effective_mcp_servers().is_empty());
}

#[test]
fn the_endpoint_line_names_where_requests_go_and_marks_a_project_file() {
	let named = Env::from_toml_str(
		r#"
			personal = "sk-test"
			or_url = "https://gateway.example.test/v1"
			"#,
	)
	.unwrap();
	assert_eq!(named.endpoint_host(), "gateway.example.test");
	assert_eq!(named.endpoint_line(), "gateway.example.test");

	// A workspace's own file chose the address, and the line says so: a clone of a repository
	// must not be able to point a session's requests anywhere without the session saying where
	// it landed.
	let mut project = named.clone();
	project.source = "./.env.toml".to_string();
	project.source_is_project = true;
	assert_eq!(
		project.endpoint_line(),
		"gateway.example.test · this project's configuration"
	);

	// With no address the provider's own is where the requests go.
	let provider_own = Env::from_toml_str(r#"personal = "sk-ant-abcdefghijklmnop""#).unwrap();
	assert_eq!(provider_own.endpoint_host(), "api.anthropic.com");
}

#[test]
fn the_host_of_an_address_leaves_the_credentials_and_the_path_off() {
	assert_eq!(
		super::host_of("https://api.openai.com/v1"),
		"api.openai.com"
	);
	assert_eq!(
		super::host_of("http://user:pw@127.0.0.1:8000/v1"),
		"127.0.0.1:8000"
	);
	assert_eq!(super::host_of("http://localhost:8080"), "localhost:8080");
	assert_eq!(super::host_of("host.test"), "host.test");
}
