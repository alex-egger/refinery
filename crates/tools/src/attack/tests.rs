use super::index::objects;
use super::*;
use crate::http::standin;
use crate::kept::scratch::Scratch;
use serde_json::Value;

/// A bundle in the shape MITRE publishes, small.
const BUNDLE_TEXT: &str = r#"{"type":"bundle","id":"bundle--1","objects":[
{"type":"identity","id":"identity--1","name":"MITRE"},
{"type":"x-mitre-collection","x_mitre_version":"20.1","modified":"2026-11-05T15:11:27.678Z","name":"Enterprise ATT&CK"},
{"type":"x-mitre-tactic","id":"x-mitre-tactic--exec","name":"Execution","x_mitre_shortname":"execution","description":"The adversary is trying to run code.(Citation: ATT&CK)","x_mitre_version":"1.0","external_references":[{"source_name":"mitre-attack","external_id":"TA0002","url":"https://attack.mitre.org/tactics/TA0002"}]},
{"type":"attack-pattern","id":"attack-pattern--t1059","name":"Command and Scripting Interpreter","description":"Adversaries may abuse [command and script interpreters](https://attack.mitre.org/techniques/T1059) to execute commands. The commands can be long, and they can be short, and a sentence may go on past where a reader wants it to stop, which is why the cut matters here, and why it is made at the end of a sentence.","kill_chain_phases":[{"kill_chain_name":"mitre-attack","phase_name":"execution"}],"x_mitre_platforms":["Windows","Linux"],"x_mitre_version":"2.7","external_references":[{"source_name":"mitre-attack","external_id":"T1059","url":"https://attack.mitre.org/techniques/T1059"}]},
{"type":"attack-pattern","id":"attack-pattern--ps","name":"PowerShell","x_mitre_is_subtechnique":true,"description":"Adversaries may abuse PowerShell commands and scripts for execution. PowerShell is a powerful interactive command-line interface.","x_mitre_platforms":["Windows","Linux","macOS"],"x_mitre_version":"1.6","external_references":[{"source_name":"mitre-attack","external_id":"T1059.001","url":"https://attack.mitre.org/techniques/T1059/001"}]},
{"type":"attack-pattern","id":"attack-pattern--old","name":"Command Wrapper (Old)","revoked":true,"description":"Revoked long ago.","external_references":[{"source_name":"mitre-attack","external_id":"T1143","url":"https://attack.mitre.org/techniques/T1143"}]},
{"type":"attack-pattern","id":"attack-pattern--hide","name":"Hide Artifacts","kill_chain_phases":[{"kill_chain_name":"mitre-attack","phase_name":"defense-evasion"}],"x_mitre_platforms":["Windows"],"x_mitre_deprecated":true,"description":"Adversaries may attempt to hide artifacts.","external_references":[{"source_name":"mitre-attack","external_id":"T1564","url":"https://attack.mitre.org/techniques/T1564"}]},
{"type":"course-of-action","id":"course-of-action--m1026","name":"Privileged Account Management","description":"Manage accounts.","external_references":[{"source_name":"mitre-attack","external_id":"M1026","url":"https://attack.mitre.org/mitigations/M1026"}]},
{"type":"course-of-action","id":"course-of-action--m1042","name":"Disable or Remove Feature or Program","description":"Remove it.","external_references":[{"source_name":"mitre-attack","external_id":"M1042","url":"https://attack.mitre.org/mitigations/M1042"}]},
{"type":"intrusion-set","id":"intrusion-set--g0016","name":"APT41","aliases":["Wicked Panda","Br0nce Root"],"description":"[APT41](https://attack.mitre.org/groups/G0016) is a threat group.","external_references":[{"source_name":"mitre-attack","external_id":"G0016","url":"https://attack.mitre.org/groups/G0016"}]},
{"type":"tool","id":"tool--empire","name":"PowerShell Empire","description":"A framework.","external_references":[{"source_name":"mitre-attack","external_id":"S0128","url":"https://attack.mitre.org/software/S0128"}]},
{"type":"x-mitre-detection-strategy","id":"x-mitre-detection-strategy--d1","name":"Detected","external_references":[{"source_name":"mitre-attack","external_id":"DET0103","url":"x"}]},
{"type":"relationship","relationship_type":"subtechnique-of","source_ref":"attack-pattern--ps","target_ref":"attack-pattern--t1059"},
{"type":"relationship","relationship_type":"revoked-by","source_ref":"attack-pattern--old","target_ref":"attack-pattern--hide"},
{"type":"relationship","relationship_type":"mitigates","source_ref":"course-of-action--m1026","target_ref":"attack-pattern--t1059"},
{"type":"relationship","relationship_type":"mitigates","source_ref":"course-of-action--m1042","target_ref":"attack-pattern--ps"},
{"type":"relationship","relationship_type":"uses","source_ref":"intrusion-set--g0016","target_ref":"attack-pattern--ps"},
{"type":"relationship","relationship_type":"uses","source_ref":"intrusion-set--g0016","target_ref":"tool--empire"},
{"type":"relationship","relationship_type":"detects","source_ref":"x-mitre-detection-strategy--d1","target_ref":"attack-pattern--t1059"}
]}"#;

fn index() -> Attack {
	attack(BUNDLE_TEXT).expect("the fixture reads")
}

fn at(index: &Attack, id: &str) -> usize {
	*index.by_id.get(&id.to_lowercase()).expect("in the index")
}

fn words(text: &str) -> Vec<String> {
	words_of(text)
}

fn ask(query: &str) -> AttackLookupArgs {
	AttackLookupArgs {
		query: query.to_string(),
		tactic: None,
		limit: None,
	}
}

#[test]
fn the_bundle_is_read_object_by_object() {
	let found = objects(BUNDLE_TEXT).unwrap();
	assert_eq!(found.len(), 19);
	for slice in &found {
		serde_json::from_str::<Value>(slice).expect("each object is JSON");
	}
	assert!(found[0].starts_with("{\"type\":\"identity\""));
	assert!(objects("{\"type\":\"bundle\"}").is_err());
	assert!(objects("{\"objects\": 7}").is_err());
	// A bracket inside a string is not a bracket, and an escape is an escape.
	let tricky =
		objects(r#"{"objects":[{"a":"{]\""},{"b":2},{"c":{"d":[1,{"e":"}"}]}}]}"#).unwrap();
	assert_eq!(tricky.len(), 3);
	assert_eq!(tricky[2], r#"{"c":{"d":[1,{"e":"}"}]}}"#);
}

#[test]
fn an_id_gives_one_object_with_what_surrounds_it() {
	let index = index();
	assert_eq!(index.version, "20.1");
	assert_eq!(index.modified, "2026-11-05");
	assert_eq!(index.entries.len(), 9);
	let found = index.one(at(&index, "T1059.001"), "NOW");
	for said in [
		"attack_lookup: T1059.001 PowerShell · a sub-technique of T1059 Command and Scripting Interpreter · ATT&CK Enterprise 20.1, as of 2026-11-05 · asked NOW\n",
		"\ntactics: execution · platforms: Windows, Linux, macOS\nAdversaries may abuse PowerShell commands and scripts for execution. PowerShell is a powerful interactive command-line interface.\n",
		"mitigations (1): M1042 Disable or Remove Feature or Program\n",
		"used by 1 groups in ATT&CK's data\n",
		"ATT&CK's version of it: 1.6\n",
		"url: https://attack.mitre.org/techniques/T1059/001\n",
	] {
		assert!(found.contains(said), "missing {said:?} in\n{found}");
	}

	let mitigation = index.one(at(&index, "M1026"), "NOW");
	assert!(
		mitigation.starts_with(
			"attack_lookup: M1026 Privileged Account Management · mitigation · ATT&CK Enterprise 20.1"
		),
		"{mitigation}"
	);
	assert!(
		mitigation.contains("mitigates: T1059 Command and Scripting Interpreter\n"),
		"{mitigation}"
	);

	// A link keeps its label.
	let group = index.one(at(&index, "G0016"), "NOW");
	assert!(
		group.contains("aliases: Wicked Panda, Br0nce Root\n"),
		"{group}"
	);
	assert!(group.contains("APT41 is a threat group.\n"), "{group}");
	assert!(
		group.contains("uses 2 techniques and software in ATT&CK's data\n"),
		"{group}"
	);

	let tactic = index.one(at(&index, "TA0002"), "NOW");
	assert!(
		tactic.contains("tactic · ATT&CK Enterprise 20.1"),
		"{tactic}"
	);
	assert!(
		tactic.contains("The adversary is trying to run code.\n"),
		"{tactic}"
	);
}

#[test]
fn a_revoked_object_and_a_deprecated_one_say_so() {
	let index = index();
	let found = index.one(at(&index, "T1143"), "NOW");
	assert!(
		found.contains("revoked: replaced by T1564 Hide Artifacts\n"),
		"{found}"
	);
	let found = index.one(at(&index, "T1564"), "NOW");
	assert!(
		found.contains("deprecated: ATT&CK no longer maintains it\n"),
		"{found}"
	);
}

#[test]
fn words_give_names_and_a_tactic_narrows_them() {
	let index = index();
	let found = index.many(&words("PowerShell!"), "", 10, "NOW");
	assert!(
		found.starts_with(
			"attack_lookup: 2 name(s) in ATT&CK Enterprise 20.1 hold every word · asked NOW\n"
		),
		"{found}"
	);
	assert!(
			found.contains("1. T1059.001 PowerShell · a sub-technique of T1059 Command and Scripting Interpreter · tactics: execution · platforms: Windows, Linux, macOS\n"),
			"{found}"
		);
	assert!(
		found.contains("2. S0128 PowerShell Empire · software\n"),
		"{found}"
	);

	let found = index.many(&words("powershell"), "defense-evasion", 10, "NOW");
	assert!(
			found.starts_with("attack_lookup: 0 name(s) in ATT&CK Enterprise 20.1 under the tactic defense-evasion hold every word"),
			"{found}"
		);
	// An alias is a name too, and a limit cuts the list.
	let found = index.many(&words("wicked"), "", 10, "NOW");
	assert!(found.contains("1. G0016 APT41 · group\n"), "{found}");
	// A revoked object comes after the live ones, and says what replaced it.
	let found = index.many(&words("command"), "", 10, "NOW");
	assert!(found.contains("2 name(s)"), "{found}");
	assert!(
		found.contains(
			"2. T1143 Command Wrapper (Old) · technique, revoked for T1564 Hide Artifacts\n"
		),
		"{found}"
	);
	let found = index.many(&words("powershell"), "", 1, "NOW");
	assert!(
		found.contains("2 name(s)") && !found.contains("2. S0128"),
		"{found}"
	);
}

#[tokio::test]
async fn the_tool_reads_a_kept_bundle_once_and_says_when_it_is_stale() {
	let (base, seen) = standin::serve(vec![
		standin::route("/attack.json", 200, "application/json", BUNDLE_TEXT),
		standin::route("/attack-down", 503, "text/plain", "later"),
		standin::route(
			"/attack-torn",
			200,
			"application/json",
			"{\"objects\":[{\"type\":\"relationship\"",
		),
	]);
	let dir = Scratch::new("attack");
	let found = attack_lookup_in(&ask("t1059"), &format!("{base}/attack.json"), Some(&dir.0))
		.await
		.unwrap();
	for said in [
		"attack_lookup: T1059 Command and Scripting Interpreter · technique · ATT&CK Enterprise 20.1, as of 2026-11-05 · asked ",
		"tactics: execution · platforms: Windows, Linux\n",
		"Adversaries may abuse command and script interpreters to execute commands. The commands can be long, and they can be short, and a sentence may go on past where a reader wants it to stop, which is why the cut matters here, and why it is made at the end of a sentence.\n",
		"mitigations (1): M1026 Privileged Account Management\n",
		"url: https://attack.mitre.org/techniques/T1059\n",
		"ATT&CK describes behaviour, not an actor: a technique's use says nothing about who used it\n",
	] {
		assert!(found.contains(said), "missing {said:?} in\n{found}");
	}
	assert_eq!(
		std::fs::read_to_string(dir.0.join("attack.json")).unwrap(),
		BUNDLE_TEXT
	);

	let unknown =
		attack_lookup_in(&ask("T9999"), &format!("{base}/attack.json"), Some(&dir.0))
			.await
			.unwrap();
	assert!(
		unknown.contains("no object of ATT&CK Enterprise has that ID"),
		"{unknown}"
	);
	let words = attack_lookup_in(
		&ask("wicked panda"),
		&format!("{base}/attack.json"),
		Some(&dir.0),
	)
	.await
	.unwrap();
	assert!(words.contains("1. G0016 APT41 · group"), "{words}");
	assert_eq!(
		seen.lock().unwrap().len(),
		1,
		"the bundle was asked for once"
	);

	let stale = Scratch::new("attack-stale");
	stale.kept("attack.json", BUNDLE_TEXT, 2);
	let found = attack_lookup_in(
		&ask("M1042"),
		&format!("{base}/attack-down"),
		Some(&stale.0),
	)
	.await
	.unwrap();
	assert!(
		found.contains("M1042 Disable or Remove Feature or Program · mitigation"),
		"{found}"
	);
	assert!(
		found.contains(
			"a copy of the bundle older than a day was read, because today's download failed"
		),
		"{found}"
	);

	let fresh = Scratch::new("attack-torn");
	let torn = attack_lookup_in(
		&ask("T1059"),
		&format!("{base}/attack-torn"),
		Some(&fresh.0),
	)
	.await;
	assert!(torn.is_err(), "a torn bundle is no bundle");
	assert!(
		!fresh.0.join("attack.json").exists(),
		"a torn bundle is kept nowhere"
	);
	let refused = attack_lookup_in(
		&AttackLookupArgs {
			limit: Some(0),
			..ask("T1059")
		},
		&format!("{base}/attack.json"),
		Some(&dir.0),
	)
	.await;
	assert!(
		refused
			.expect_err("refused")
			.to_string()
			.contains("limit must be 1..=50")
	);
}

/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_attack`
#[tokio::test]
#[ignore = "downloads the real bundle, 55 MB"]
async fn live_attack_bundle() {
	let started = std::time::Instant::now();
	for (query, tactic) in [("T1059.001", None), ("powershell", Some("execution"))] {
		let found = attack_lookup_in(
			&AttackLookupArgs {
				query: query.to_string(),
				tactic: tactic.map(str::to_string),
				limit: Some(5),
			},
			BUNDLE,
			None,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- {query}, {:?}\n{found}", started.elapsed());
	}
}
