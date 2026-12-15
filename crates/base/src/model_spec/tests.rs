use super::*;

#[test]
fn model_spec_serde_and_from_str_roundtrip() {
	let kimi = ModelSpec::default();
	assert_eq!(kimi, ModelSpec::Kimi);
	assert_eq!(kimi.as_str(), DEFAULT_MODEL);
	assert_eq!("default".parse::<ModelSpec>().unwrap(), ModelSpec::Kimi);
	for removed in [
		"carbon",
		"google/gemini-4-carbon",
		"flash",
		"gemini-flash",
		"google/gemini-3.8-flash",
	] {
		let error = removed.parse::<ModelSpec>().unwrap_err();
		assert!(error.to_string().contains("removed"), "{error}");
		assert!(error.to_string().contains("kimi"), "{error}");
	}

	let cheap: ModelSpec = "cheap".parse().unwrap();
	assert_eq!(cheap, ModelSpec::Cheap);
	assert_eq!(cheap.as_str(), CHEAP_MODEL);

	let custom: ModelSpec = serde_json::from_str("\"anthropic/claude-sonnet-4\"").unwrap();
	assert_eq!(
		serde_json::to_string(&custom).unwrap(),
		"\"anthropic/claude-sonnet-4\""
	);
}

#[test]
fn model_spec_parses_full_ids_and_selective_aliases() {
	for alias in ["glm", "glm-5.3", "glm_5_3", "GLM", GLM_5_3] {
		let spec: ModelSpec = alias.parse().unwrap();
		assert_eq!(spec, ModelSpec::Glm, "alias {alias}");
		assert_eq!(spec.as_str(), GLM_5_3);
	}
	for alias in ["kimi", "kimi-k31", "kimi-k3.1-pro", "KIMI_K31", KIMI_K31] {
		let spec: ModelSpec = alias.parse().unwrap();
		assert_eq!(spec, ModelSpec::Kimi, "alias {alias}");
		assert_eq!(spec.as_str(), KIMI_K31);
	}

	let full_hy4: ModelSpec = HY4.parse().unwrap();
	assert_eq!(full_hy4, ModelSpec::Hy4);
	assert_eq!(full_hy4.as_str(), HY4);

	// The pre-existing bare alias still resolves to the cheap flash preset.
	for alias in ["hy4", "HY4", "cheap", "mini", CHEAP_MODEL] {
		assert_eq!(
			alias.parse::<ModelSpec>().unwrap(),
			ModelSpec::Cheap,
			"alias {alias}"
		);
	}

	for alias in ["local", "Liquid", "lfm2.5-1.2b-instruct", LOCAL_MODEL] {
		assert_eq!(
			alias.parse::<ModelSpec>().unwrap(),
			ModelSpec::Local,
			"{alias}"
		);
	}
	assert_eq!(ModelSpec::Local.as_str(), LOCAL_MODEL);

	// Every preset round-trips through its documented full provider ID.
	for spec in [
		ModelSpec::Glm,
		ModelSpec::Kimi,
		ModelSpec::Hy4,
		ModelSpec::Local,
	] {
		let json = serde_json::to_string(&spec).unwrap();
		assert_eq!(serde_json::from_str::<ModelSpec>(&json).unwrap(), spec);
	}
}

#[test]
fn a_model_on_this_machine_is_not_hosted_and_every_other_one_is() {
	assert!(!ModelSpec::Local.is_hosted());
	assert!(ModelSpec::Kimi.is_hosted());
	assert!(ModelSpec::Glm.is_hosted());
	assert!(ModelSpec::Cheap.is_hosted());
	assert!(ModelSpec::Hy4.is_hosted());
	assert!(ModelSpec::Custom("gpt-5.4".to_string()).is_hosted());
}
