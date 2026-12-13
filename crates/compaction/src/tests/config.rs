use super::*;

#[test]
fn compaction_mode_aliases_and_toml_overrides() {
	let aliases: &[(&str, CompactionMode)] = &[
		("off", CompactionMode::Off),
		("none", CompactionMode::Off),
		("disabled", CompactionMode::Off),
		("manual", CompactionMode::Off),
		("conservative", CompactionMode::Conservative),
		("gentle", CompactionMode::Conservative),
		("low", CompactionMode::Conservative),
		("safe", CompactionMode::Conservative),
		("balanced", CompactionMode::Balanced),
		("default", CompactionMode::Balanced),
		("normal", CompactionMode::Balanced),
		("standard", CompactionMode::Balanced),
		("aggressive", CompactionMode::Aggressive),
		("agg", CompactionMode::Aggressive),
		("high", CompactionMode::Aggressive),
		("tight", CompactionMode::Aggressive),
		("ultra", CompactionMode::Ultra),
		("max", CompactionMode::Ultra),
		("extreme", CompactionMode::Ultra),
		("maximum", CompactionMode::Ultra),
	];
	for &(raw, expected) in aliases {
		assert_eq!(CompactionMode::parse(raw), Some(expected), "{raw}");
		assert_eq!(
			CompactionMode::parse(&raw.to_ascii_uppercase()),
			Some(expected),
			"{raw} (uppercase)"
		);
	}
	assert_eq!(CompactionMode::parse("nope"), None);
	assert_eq!(
		"  AgG ".parse::<CompactionMode>().unwrap(),
		CompactionMode::Aggressive
	);
	assert_eq!(CompactionMode::Ultra.to_string(), "ultra");
	assert_eq!(CompactionMode::Balanced.as_str(), "balanced");

	#[derive(serde::Deserialize)]
	struct ConfigFile {
		compaction: CompactionConfig,
	}

	let preset: ConfigFile = toml::from_str("[compaction]\nmode = \"ultra\"\n").unwrap();
	assert_eq!(preset.compaction.mode, CompactionMode::Ultra);
	assert_eq!(preset.compaction.auto_prune_tokens, 2_500);
	assert_eq!(preset.compaction.keep_messages, 6);
	assert_eq!(preset.compaction.keep_tool_turns, 0);
	assert!(preset.compaction.compress_assistant_prose);

	let overridden: ConfigFile =
		toml::from_str("[compaction]\nmode = \"aggressive\"\nkeep_messages = 8\n").unwrap();
	assert_eq!(overridden.compaction.mode, CompactionMode::Aggressive);
	assert_eq!(overridden.compaction.keep_messages, 8);
	assert_eq!(overridden.compaction.auto_prune_tokens, 8_000);
	assert_eq!(overridden.compaction.prune_char_threshold, 120);
	assert!(overridden.compaction.compact_rollup);

	let alias: ConfigFile =
		toml::from_str("[compaction]\nmode = \"max\"\nauto_prune_tokens = 10\n").unwrap();
	assert_eq!(alias.compaction.mode, CompactionMode::Ultra);
	assert_eq!(alias.compaction.auto_prune_tokens, 500);
}

#[test]
fn runtime_config_is_sanitized_after_updates() {
	let runtime = CompactionRuntime(RwLock::new(CompactionConfig::default()));
	assert_eq!(runtime.snapshot().mode, CompactionMode::Balanced);
	let cfg = runtime.set_mode(CompactionMode::Ultra);
	assert_eq!(cfg.mode, CompactionMode::Ultra);
	assert_eq!(runtime.snapshot().auto_prune_tokens, 2_500);

	let cfg = runtime.update(|cfg| {
		cfg.auto_prune_tokens = 1;
		cfg.keep_messages = 1;
		cfg.prune_char_threshold = 1;
	});
	assert_eq!(cfg.auto_prune_tokens, 500);
	assert_eq!(cfg.keep_messages, 2);
	assert_eq!(cfg.prune_char_threshold, 20);
	assert_eq!(runtime.snapshot(), cfg);
}
