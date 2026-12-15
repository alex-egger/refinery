use super::*;

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

/// A checksum as the Hub's LFS entries carry it: sixty-four hex digits.
const SHA: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

/// A stand-in Hub on this machine: answers what it was told to answer for a request line, and
/// keeps every line it was asked.
struct StandIn {
	/// `http://127.0.0.1:<port>`, as [`Hub::at`] takes it.
	base: String,
	asked: Arc<Mutex<Vec<String>>>,
}

impl StandIn {
	/// A server that answers `GET <path>` with `body`, and `404` where nothing was said for the
	/// path.
	fn answering(answers: Vec<(String, String)>) -> Self {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let port = listener.local_addr().unwrap().port();
		let asked = Arc::new(Mutex::new(Vec::new()));
		let told = asked.clone();
		std::thread::spawn(move || {
			for stream in listener.incoming().flatten().take(96) {
				let mut stream = stream;
				let mut request = [0; 8192];
				let read = Read::read(&mut stream, &mut request).unwrap_or(0);
				let line = String::from_utf8_lossy(&request[..read])
					.lines()
					.next()
					.unwrap_or_default()
					.to_string();
				let path = line
					.split_whitespace()
					.nth(1)
					.unwrap_or_default()
					.to_string();
				told.lock()
					.unwrap_or_else(|error| error.into_inner())
					.push(path.clone());
				let (status, body) = match answers.iter().find(|(kept, _)| *kept == path) {
					Some((_, body)) => ("200 OK".to_string(), body.clone()),
					None => ("404 Not Found".to_string(), "{}".to_string()),
				};
				let _ = write!(
					stream,
					"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: \
					 {}\r\nConnection: close\r\n\r\n{body}",
					body.len()
				);
			}
		});
		Self {
			base: format!("http://127.0.0.1:{port}"),
			asked,
		}
	}

	/// Every request line it got, in the order they came.
	fn asked(&self) -> Vec<String> {
		self.asked
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.clone()
	}
}

/// The path a listing for `publisher` is asked at, without words.
fn listing_path(publisher: &str) -> String {
	format!(
		"/api/models?author={publisher}&filter=gguf&sort=downloads&direction=-1&limit={LOOKED_AT}"
	)
}

/// The same, with words.
fn listing_path_for(publisher: &str, words: &str) -> String {
	format!("{}&search={words}", listing_path(publisher))
}

/// What a stand-in answers the publishers with: one listing per publisher, the body an entry
/// names it with, and an empty listing for every publisher no entry names.
fn listings(listed: &[(&str, &str)]) -> Vec<(String, String)> {
	PUBLISHERS
		.iter()
		.map(|one| {
			let body = listed
				.iter()
				.find(|(publisher, _)| *publisher == *one)
				.map(|(_, body)| (*body).to_string())
				.unwrap_or_else(|| "[]".to_string());
			(listing_path(one), body)
		})
		.collect()
}

/// The listing the Hub answers a publisher's search with: names and downloads.
fn listing(ids: &[(&str, u64)]) -> String {
	let listed: Vec<String> = ids
		.iter()
		.map(|(id, downloads)| format!(r#"{{"id":"{id}","downloads":{downloads}}}"#))
		.collect();
	format!("[{}]", listed.join(","))
}

/// One sibling of a detail answer: a file, its size, and its LFS entry where it has one.
fn sibling(file: &str, bytes: u64, sha256: Option<&str>) -> Value {
	let mut one = serde_json::json!({"rfilename": file, "size": bytes, "blobId": "0123"});
	if let Some(sha256) = sha256 {
		one["lfs"] = serde_json::json!({"oid": sha256, "size": bytes, "pointerSize": 134});
	}
	one
}

/// The `gguf` details of a detail answer, its numbers written as the Hub writes them: as
/// numbers, or as strings where `as_strings` says so.
fn gguf_details(architecture: &str, total: u64, as_strings: bool) -> Value {
	let (total, context) = if as_strings {
		(Value::from(total.to_string()), Value::from("40960"))
	} else {
		(Value::from(total), Value::from(40960))
	};
	serde_json::json!({
		"total": total,
		"architecture": architecture,
		"context_length": context,
		"chat_template": "{%- for message in messages %}",
		"totalFileSize": total,
	})
}

/// The detail answer for one repository, with everything the search needs of it.
fn detail(
	repo: &str,
	downloads: u64,
	license: Option<&str>,
	gated: Value,
	gguf: Option<Value>,
	siblings: Vec<Value>,
) -> Value {
	let mut one = serde_json::json!({
		"id": repo,
		"sha": "d7f544eead698dbd1f15126ef60b45a1e1933222",
		"gated": gated,
		"downloads": downloads,
	});
	if let Some(license) = license {
		one["cardData"] = serde_json::json!({"license": license, "language": ["en"]});
	}
	if let Some(gguf) = gguf {
		one["gguf"] = gguf;
	}
	one["siblings"] = Value::Array(siblings);
	one
}

/// The detail answer for a repository that is offered, as `gguf` spells it.
fn offered(
	repo: &str,
	downloads: u64,
	architecture: &str,
	total: u64,
	siblings: Vec<Value>,
) -> Value {
	detail(
		repo,
		downloads,
		Some("apache-2.0"),
		Value::Bool(false),
		Some(gguf_details(architecture, total, false)),
		siblings,
	)
}

/// A repository asked for by name, answered at its place.
fn answered_at(hub_repo: &str, answer: Value) -> (String, String) {
	(
		format!("/api/models/{hub_repo}?blobs=true"),
		answer.to_string(),
	)
}

#[tokio::test]
async fn a_search_asks_each_publisher_once_and_says_nothing_where_there_are_no_words() {
	let stand_in = StandIn::answering(
		PUBLISHERS
			.iter()
			.map(|publisher| (listing_path(publisher), "[]".to_string()))
			.collect(),
	);
	let hits = Hub::at(&stand_in.base).unwrap().search("").await.unwrap();
	assert!(hits.is_empty());
	let asked = stand_in.asked();
	assert_eq!(asked.len(), PUBLISHERS.len(), "{asked:?}");
	// One listing per publisher, each at the query the search is, and no words where none were
	// given.
	for publisher in PUBLISHERS {
		assert!(
			asked.contains(&listing_path(publisher)),
			"{publisher} was not asked: {asked:?}"
		);
	}
	assert!(
		asked.iter().all(|path| !path.contains("search")),
		"{asked:?}"
	);
}

#[tokio::test]
async fn a_search_names_the_words_it_was_given() {
	let stand_in = StandIn::answering(
		PUBLISHERS
			.iter()
			.map(|publisher| (listing_path_for(publisher, "qwen3"), "[]".to_string()))
			.collect(),
	);
	let hits = Hub::at(&stand_in.base)
		.unwrap()
		.search("qwen3")
		.await
		.unwrap();
	assert!(hits.is_empty());
	assert!(
		stand_in
			.asked()
			.iter()
			.all(|path| path.ends_with("&search=qwen3")),
		"{:?}",
		stand_in.asked()
	);
}

#[tokio::test]
async fn a_dense_and_a_mixture_of_experts_repository_are_read_whatever_the_numbers_came_as() {
	let mut answers = listings(&[
		("unsloth", &listing(&[("unsloth/Qwen3-1.7B-GGUF", 608_639)])),
		("Qwen", &listing(&[("Qwen/Qwen3-Next-80B-GGUF", 40)])),
	]);
	// The dense one answers with its numbers as numbers; the mixture-of-experts one with its
	// numbers as strings, as the Hub's own tools have been seen to write them.
	answers.push(answered_at(
		"unsloth/Qwen3-1.7B-GGUF",
		offered(
			"unsloth/Qwen3-1.7B-GGUF",
			608_639,
			"qwen3",
			1_720_574_976,
			vec![
				sibling(".gitattributes", 3135, None),
				sibling("Qwen3-1.7B-mmproj.gguf", 44_000_000, Some(SHA)),
				sibling("Qwen3-1.7B-Q4_K_M.gguf", 1_107_409_472, Some(SHA)),
				sibling("Qwen3-1.7B-Q8_0.gguf", 1_820_000_000, Some(SHA)),
			],
		),
	));
	answers.push(answered_at(
		"Qwen/Qwen3-Next-80B-GGUF",
		detail(
			"Qwen/Qwen3-Next-80B-GGUF",
			40,
			None,
			Value::Bool(false),
			Some(gguf_details("qwen3next", 80_800_000_000, true)),
			vec![
				sibling("Qwen3-Next-80B-Q4_K_M.gguf", 45_000_000_000, Some(SHA)),
				sibling("Qwen3-Next-80B-Q8_0.gguf", 85_000_000_000, Some(SHA)),
			],
		),
	));
	let stand_in = StandIn::answering(answers);
	let hits = Hub::at(&stand_in.base).unwrap().search("").await.unwrap();
	// Two came back, the mixture-of-experts one first, though a tenth as many downloaded it.
	assert_eq!(hits.len(), 2, "{hits:?}");
	assert_eq!(hits[0].repo, "Qwen/Qwen3-Next-80B-GGUF");
	assert_eq!(hits[1].repo, "unsloth/Qwen3-1.7B-GGUF");

	let moe = &hits[0];
	assert!(moe.is_moe());
	assert_eq!(moe.moe, Some(None), "the name tells no active count");
	assert_eq!(moe.active(), None);
	assert_eq!(moe.parameters, 80_800_000_000, "the count came as a string");
	assert_eq!(moe.context_length, 40_960, "the context came as a string");
	assert_eq!(moe.publisher, "Qwen");
	assert_eq!(moe.title, "Qwen3-Next-80B-GGUF");
	assert_eq!(moe.revision, "d7f544eead698dbd1f15126ef60b45a1e1933222");
	assert_eq!(moe.license, None);
	assert_eq!(
		moe.quants
			.iter()
			.map(|quant| quant.file.as_str())
			.collect::<Vec<_>>(),
		["Qwen3-Next-80B-Q4_K_M.gguf", "Qwen3-Next-80B-Q8_0.gguf"],
		"the files are offered smallest first"
	);

	let dense = &hits[1];
	assert!(!dense.is_moe());
	assert_eq!(dense.moe, None);
	assert_eq!(
		dense.active(),
		Some(1_720_574_976),
		"a dense model computes with all of it"
	);
	assert_eq!(dense.license.as_deref(), Some("apache-2.0"));
	assert_eq!(dense.downloads, 608_639);
	// The projector of a vision model is no chat model's file, and no file of the repository is
	// offered for the search to hand out.
	assert_eq!(
		dense
			.quants
			.iter()
			.map(|quant| quant.file.as_str())
			.collect::<Vec<_>>(),
		["Qwen3-1.7B-Q4_K_M.gguf", "Qwen3-1.7B-Q8_0.gguf"]
	);
	// And the default is the quantisation the catalogue pins, where there is one.
	assert_eq!(
		dense.default_quant().map(|quant| quant.file.as_str()),
		Some("Qwen3-1.7B-Q4_K_M.gguf")
	);
}

/// The ways a repository fails a condition: the repository, the words the refusal carries, and
/// the detail answer that fails it.
fn refusals() -> Vec<(&'static str, &'static str, Value)> {
	let files = vec![
		sibling("Model-Q4_K_M.gguf", 1_107_409_472, Some(SHA)),
		sibling("Model-mmproj.gguf", 44_000_000, Some(SHA)),
	];
	let without_template = serde_json::json!({
		"total": 1_720_574_976,
		"architecture": "qwen3",
		"context_length": 40960,
	});
	vec![
		(
			"openai/GPT2-GGUF",
			"openai is not a publisher the search offers",
			offered("openai/GPT2-GGUF", 10, "gpt2", 500_000_000, files.clone()),
		),
		(
			"Qwen/Qwen3-1.7B-GGUF",
			"it is gated",
			detail(
				"Qwen/Qwen3-1.7B-GGUF",
				11,
				None,
				Value::Bool(true),
				Some(gguf_details("qwen3", 1_720_574_976, false)),
				files.clone(),
			),
		),
		(
			"Qwen/Qwen3-1.7B-GGUF",
			"it is gated",
			detail(
				"Qwen/Qwen3-1.7B-GGUF",
				12,
				None,
				Value::from("manual"),
				Some(gguf_details("qwen3", 1_720_574_976, false)),
				files.clone(),
			),
		),
		(
			"Qwen/Qwen3-1.7B-GGUF",
			"no GGUF details",
			detail(
				"Qwen/Qwen3-1.7B-GGUF",
				13,
				None,
				Value::Bool(false),
				None,
				files.clone(),
			),
		),
		(
			"Qwen/Qwen3-1.7B-GGUF",
			"no chat template",
			detail(
				"Qwen/Qwen3-1.7B-GGUF",
				14,
				None,
				Value::Bool(false),
				Some(without_template),
				files.clone(),
			),
		),
		(
			"Qwen/GPT2-GGUF",
			"its architecture gpt2 is not one the pinned engine loads",
			offered("Qwen/GPT2-GGUF", 15, "gpt2", 500_000_000, files.clone()),
		),
		(
			"Qwen/Qwen3-1.7B-GGUF",
			"a size and a checksum",
			detail(
				"Qwen/Qwen3-1.7B-GGUF",
				16,
				None,
				Value::Bool(false),
				Some(gguf_details("qwen3", 1_720_574_976, false)),
				vec![sibling("Model-Q4_K_M.gguf", 1_107_409_472, None)],
			),
		),
		(
			"Qwen/Qwen3-1.7B-GGUF",
			"a size and a checksum",
			detail(
				"Qwen/Qwen3-1.7B-GGUF",
				17,
				None,
				Value::Bool(false),
				Some(gguf_details("qwen3", 1_720_574_976, false)),
				vec![sibling("Model-mmproj.gguf", 44_000_000, Some(SHA))],
			),
		),
		// The tokenizer of each of these carries the chat template of its family, as the Hub said
		// of them on 2026-12-15, and each is of the engine's architecture: only the name tells.
		(
			"Qwen/Qwen3-Embedding-0.6B-GGUF",
			"its name says embedding, and it is not a chat model",
			offered(
				"Qwen/Qwen3-Embedding-0.6B-GGUF",
				20,
				"qwen3",
				596_000_000,
				files.clone(),
			),
		),
		(
			"Qwen/Qwen3-Reranker-0.6B-Q8_0-GGUF",
			"its name says reranker, and it is not a chat model",
			offered(
				"Qwen/Qwen3-Reranker-0.6B-Q8_0-GGUF",
				21,
				"qwen3",
				596_000_000,
				files.clone(),
			),
		),
		(
			"ggml-org/Qwen3-0.6B-Base-GGUF",
			"its name says base, and it is not a chat model",
			offered(
				"ggml-org/Qwen3-0.6B-Base-GGUF",
				22,
				"qwen3",
				752_000_000,
				files.clone(),
			),
		),
		(
			"Qwen/Qwen3-VL-GGUF",
			"its name says vl, and it is not a chat model",
			offered(
				"Qwen/Qwen3-VL-GGUF",
				23,
				"qwen3",
				1_720_574_976,
				files.clone(),
			),
		),
	]
}

#[tokio::test]
async fn a_repository_that_fails_a_condition_is_dropped_and_the_rest_are_offered() {
	let good = "unsloth/Qwen3-1.7B-GGUF";
	let refused = refusals();
	let mut listed: Vec<(&str, u64)> = refused
		.iter()
		.map(|(repo, _, answer)| (*repo, answer["downloads"].as_u64().unwrap_or(10)))
		.collect();
	listed.push((good, 100_000));
	let mut answers = listings(&[("unsloth", &listing(&listed))]);
	for (repo, _, answer) in &refused {
		answers.push(answered_at(repo, answer.clone()));
	}
	answers.push(answered_at(
		good,
		offered(
			good,
			100_000,
			"qwen3",
			1_720_574_976,
			vec![sibling("Qwen3-1.7B-Q4_K_M.gguf", 1_107_409_472, Some(SHA))],
		),
	));
	let stand_in = StandIn::answering(answers);
	let hits = Hub::at(&stand_in.base).unwrap().search("").await.unwrap();
	assert_eq!(
		hits.iter().map(|hit| hit.repo.as_str()).collect::<Vec<_>>(),
		[good],
		"only the one that meets every condition is offered"
	);
}

#[tokio::test]
async fn a_repository_asked_by_name_is_refused_with_the_condition_it_failed() {
	for (repo, about, answer) in refusals() {
		let stand_in = StandIn::answering(vec![answered_at(repo, answer)]);
		let said = Hub::at(&stand_in.base)
			.unwrap()
			.repository(repo)
			.await
			.err()
			.map(|error| error.to_string())
			.unwrap_or_default();
		assert!(said.contains(about), "{about}: {said}");
		assert!(said.contains(repo), "{about}: {said}");
	}
}

#[tokio::test]
async fn a_repository_asked_by_name_is_offered_where_it_meets_every_condition() {
	let stand_in = StandIn::answering(vec![answered_at(
		"Qwen/Qwen3-30B-A3B-GGUF",
		offered(
			"Qwen/Qwen3-30B-A3B-GGUF",
			88_888,
			"qwen3moe",
			30_538_673_152,
			vec![sibling(
				"Qwen3-30B-A3B-Q4_K_M.gguf",
				18_635_539_968,
				Some(SHA),
			)],
		),
	)]);
	let hit = Hub::at(&stand_in.base)
		.unwrap()
		.repository("Qwen/Qwen3-30B-A3B-GGUF")
		.await
		.unwrap();
	assert_eq!(hit.repo, "Qwen/Qwen3-30B-A3B-GGUF");
	assert_eq!(
		hit.moe,
		Some(Some(3_000_000_000)),
		"the name spells the active count"
	);
	assert_eq!(hit.parameters, 30_538_673_152);
}

#[tokio::test]
async fn where_no_publisher_answers_the_search_says_so() {
	let stand_in = StandIn::answering(Vec::new());
	let error = Hub::at(&stand_in.base)
		.unwrap()
		.search("anything")
		.await
		.err()
		.map(|error| error.to_string())
		.unwrap_or_default();
	assert!(error.contains("Hugging Face Hub"), "{error}");
}

/// A repository the parser has no part in, for the tests of the two quantisations and the
/// address a file is fetched at.
fn a_hit(files: &[(&str, u64)]) -> Hit {
	let mut quants: Vec<Quant> = files
		.iter()
		.map(|(file, bytes)| Quant {
			file: (*file).to_string(),
			bytes: *bytes,
			sha256: SHA.to_string(),
		})
		.collect();
	quants.sort_by_key(|quant| quant.bytes);
	Hit {
		repo: "Qwen/Qwen3-30B-A3B-GGUF".to_string(),
		publisher: "Qwen".to_string(),
		title: "Qwen3-30B-A3B-GGUF".to_string(),
		revision: "bc640142c66e1fdd12af0bd68f40445458f3869b".to_string(),
		downloads: 100,
		license: Some("apache-2.0".to_string()),
		architecture: "qwen3moe".to_string(),
		parameters: 30_538_673_152,
		moe: Some(Some(3_000_000_000)),
		context_length: 40_960,
		quants,
	}
}

#[test]
fn no_file_is_offered_that_the_engine_cannot_read() {
	// What the engine reads straight from a file, as it listed on 2026-12-15, in every spelling
	// the quantisers use for it.
	let kept = [
		("Model-Q5_0.gguf", 8),
		("Model-Q4_0.gguf", 9),
		("Model-Q4_K_M.gguf", 11),
		("Model-UD-Q4_K_XL.gguf", 12),
		("Model-Q6_K_L.gguf", 14),
		("Model-f16.gguf", 20),
	];
	// What it does not: the importance-matrix and ternary types, the repacked Q4_0 family, MXFP4,
	// and a file of the Q2_K or Q3_K family, whose recipes put the first of those inside them,
	// as the engine said of two of bartowski's files that day. One shard of a model split across
	// files is no model either.
	let left_out = [
		"Model-IQ4_NL.gguf",
		"Model-IQ2_XXS.gguf",
		"Model-UD-IQ3_XXS.gguf",
		"Model-TQ1_0.gguf",
		"Model-Q4_0_4_4.gguf",
		"Model-Q4_0_8_8.gguf",
		"Model-MXFP4.gguf",
		"Model-Q2_K.gguf",
		"Model-Q2_K_L.gguf",
		"Model-UD-Q2_K_XL.gguf",
		"Model-Q3_K_S.gguf",
		"Model-Q3_K_M.gguf",
		"Model-Q3_K_XL.gguf",
		"Model-UD-Q3_K_XL.gguf",
		"Model-Q4_K_M-00001-of-00002.gguf",
		"Model-Q4_K_M-00002-of-00002.gguf",
	];
	let mut files: Vec<Value> = kept
		.iter()
		.map(|(file, bytes)| sibling(file, *bytes, Some(SHA)))
		.collect();
	files.extend(left_out.iter().map(|file| sibling(file, 7, Some(SHA))));
	let hit = hit_of(&offered(
		"unsloth/Model-GGUF",
		10,
		"llama",
		500_000_000,
		files,
	))
	.unwrap();
	assert_eq!(
		hit.quants
			.iter()
			.map(|quant| quant.file.as_str())
			.collect::<Vec<_>>(),
		kept.iter().map(|(file, _)| *file).collect::<Vec<_>>(),
		"only what the engine reads is offered, smallest first"
	);
	// A repository with nothing else has no file to offer.
	let nothing_else = vec![
		sibling("Model-IQ4_NL.gguf", 7, Some(SHA)),
		sibling("Model-Q2_K.gguf", 8, Some(SHA)),
		sibling("Model-Q3_K_S.gguf", 9, Some(SHA)),
	];
	assert!(
		hit_of(&offered(
			"unsloth/Model-GGUF",
			10,
			"llama",
			500_000_000,
			nothing_else
		))
		.is_err()
	);
}

#[test]
fn the_default_quant_is_q4_k_m_or_the_file_nearest_its_six_tenths() {
	// Where the repository has one, Q4_K_M.
	let hit = a_hit(&[
		("Model-Q2_K.gguf", 7),
		("Model-Q4_K_M.gguf", 11),
		("Model-Q8_0.gguf", 20),
	]);
	assert_eq!(
		hit.default_quant().map(|quant| quant.file.as_str()),
		Some("Model-Q4_K_M.gguf")
	);
	// Where it has none, the one nearest to 60% of the largest: 6 of 10, and 5 is nearer than 7.
	let hit = a_hit(&[
		("Model-Q2_K.gguf", 7),
		("Model-Q3_K_S.gguf", 5),
		("Model-Q8_0.gguf", 10),
	]);
	assert_eq!(
		hit.default_quant().map(|quant| quant.file.as_str()),
		Some("Model-Q3_K_S.gguf")
	);
	// Of two as near, the smaller file: 2 and 10 are both 4 from 6.
	let hit = a_hit(&[("Model-Q2_K.gguf", 2), ("Model-Q8_0.gguf", 10)]);
	assert_eq!(
		hit.default_quant().map(|quant| quant.file.as_str()),
		Some("Model-Q2_K.gguf")
	);
	// And nothing is offered where there is nothing to choose from.
	assert_eq!(a_hit(&[]).default_quant(), None);
}

#[test]
fn a_quant_by_name_and_the_address_its_file_comes_from() {
	let hit = a_hit(&[("Qwen3-30B-A3B-Q4_K_M.gguf", 18_635_539_968)]);
	let quant = hit.quant("Qwen3-30B-A3B-Q4_K_M.gguf").unwrap();
	assert_eq!(hit.quant("Qwen3-30B-A3B-Q8_0.gguf"), None);
	assert_eq!(
		hit.file_url(ENDPOINT, quant),
		format!(
			"{ENDPOINT}/Qwen/Qwen3-30B-A3B-GGUF/resolve/{}/Qwen3-30B-A3B-Q4_K_M.gguf",
			hit.revision
		)
	);
	// A space in a name goes out as a URL writes it.
	let spaced = a_hit(&[("My Model-Q4_K_M.gguf", 10)]);
	let quant = spaced.quant("My Model-Q4_K_M.gguf").unwrap();
	assert_eq!(
		spaced.file_url("http://127.0.0.1:1", quant),
		"http://127.0.0.1:1/Qwen/Qwen3-30B-A3B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/My%20Model-Q4_K_M.gguf"
	);
}

#[test]
fn the_active_count_is_the_name_s_or_none() {
	let table = [
		("Qwen3-30B-A3B-GGUF", Some(3_000_000_000)),
		("Qwen3-235B-A22B-GGUF", Some(22_000_000_000)),
		("Qwen3-30B-A3.3B-GGUF", Some(3_300_000_000)),
		("qwen3-30b-a3b-gguf", Some(3_000_000_000)),
		("gpt-oss-20b-GGUF", Some(3_600_000_000)),
		("gpt-oss-120b-GGUF", Some(5_100_000_000)),
		("Qwen3-Next-80B-GGUF", None),
		("Qwen3-32B-GGUF", None),
		("", None),
	];
	for (name, active) in table {
		assert_eq!(active_of(name), active, "{name}");
	}
}

#[test]
fn how_a_hit_reads_on_a_list_on_its_quantisations_and_on_the_confirmation() {
	let roomy = crate::machine::Machine {
		memory: 128_000_000_000,
		free_disk: 0,
	};
	let mut hit = a_hit(&[
		("Qwen3-30B-A3B-Q2_K.gguf", 12_000_000_000),
		("Qwen3-30B-A3B-Q4_K_M.gguf", 18_000_000_000),
	]);
	hit.downloads = 1_234_567;
	// The file Enter would fetch, all the parameters and the active ones, how it stands, who
	// publishes it, and how many downloaded it.
	assert_eq!(
		hit.note(roomy),
		"18.0 GB · 30B in 3B active · comfortable · steady · Qwen · 1.2M downloads"
	);
	let smaller = crate::machine::Machine {
		memory: 64_000_000_000,
		free_disk: 0,
	};
	assert!(
		hit.note(smaller).contains("· fits · steady ·"),
		"{}",
		hit.note(smaller)
	);
	// A dense model's pace is by all of its parameters.
	let mut dense = a_hit(&[("Qwen3-1.7B-Q4_K_M.gguf", 1_100_000_000)]);
	dense.moe = None;
	dense.parameters = 1_720_574_976;
	assert_eq!(
		dense.note(roomy),
		"1.1 GB · 1.7B · comfortable · quick · Qwen · 100 downloads"
	);
	// A mixture-of-experts model whose name tells no active count is said so, and not judged.
	let mut uncounted = hit.clone();
	uncounted.moe = Some(None);
	assert_eq!(
		uncounted.note(roomy),
		"18.0 GB · 30B, mixture of experts · comfortable · of unknown pace · Qwen · 1.2M downloads"
	);
	// And nothing is judged against a machine whose memory could not be read.
	assert!(
		hit.note(crate::machine::Machine {
			memory: 0,
			free_disk: 0
		})
		.contains("· not judged ·")
	);

	// The quantisations, one row each.
	let quant = hit.quant("Qwen3-30B-A3B-Q4_K_M.gguf").unwrap();
	assert_eq!(
		hit.quant_note(quant, roomy),
		"Q4_K_M · 18.0 GB · comfortable · steady"
	);

	// The model's name once picked: the model and its quant, or the file where it is not named
	// for the model.
	assert_eq!(hit.picked_title(quant), "Qwen3-30B-A3B (Q4_K_M)");
	assert_eq!(
		hit.picked_title(a_hit(&[("other.gguf", 1)]).quant("other.gguf").unwrap()),
		"other"
	);

	// The confirmation: who publishes it and under what, what it is pinned to, and what it asks.
	assert_eq!(
		hit.confirm(quant, roomy),
		vec![
			"Qwen · apache-2.0 · 1.2M downloads".to_string(),
			format!("pinned to commit bc640142c66e and to sha256 {}", &SHA[..12]),
			"18.0 GB · about 22.5 GB of memory · comfortable".to_string(),
		]
	);
	let mut unlicensed = hit.clone();
	unlicensed.license = None;
	unlicensed.downloads = 608_639;
	assert!(
		unlicensed.confirm(quant, roomy)[0]
			.contains("Qwen · no licence named · 608.6K downloads"),
		"{}",
		unlicensed.confirm(quant, roomy)[0]
	);
}

#[test]
fn a_new_hub_takes_only_a_loopback_of_this_machine_from_the_environment() {
	for given in [
		"http://127.0.0.1:18421",
		"http://127.0.0.1:80",
		"http://[::1]:8080",
	] {
		assert_eq!(endpoint_of(Some(given)), given, "{given}");
		assert!(is_loopback_endpoint(given), "{given}");
	}
	for refused in [
		None,
		Some(""),
		Some("https://example.com"),
		Some("http://localhost:18421"),
		Some("http://example.com:80"),
		Some("http://127.0.0.1:18421/v1"),
		Some("http://127.0.0.1:18421?q=x"),
		Some("http://127.0.0.1:18421#f"),
		Some("https://127.0.0.1:18421"),
		Some("http://127.0.0.1:99999"),
		Some("http://127.0.0.1:18a21"),
		Some("http://127.0.0.1:"),
	] {
		assert_eq!(
			endpoint_of(refused),
			ENDPOINT,
			"{refused:?} is not this machine's own loopback, so it is not taken"
		);
	}
}

/// A test run as the child of one of the two tests below, which set [`ENV_ENDPOINT`] for the
/// child alone: setting a variable in one's own process is a race with every other test in this
/// binary, and edition 2024 makes it unsafe to make, so the environment is read for real in a
/// process of its own.
fn for_the_child_of_the_environment_tests() {
	let exe = std::env::current_exe().unwrap();
	for (value, expected) in [
		("http://127.0.0.1:18421", "http://127.0.0.1:18421"),
		("https://example.com", ENDPOINT),
	] {
		let status = std::process::Command::new(&exe)
			.args([
				"hub::tests::the_environment_says_where_a_new_hub_points",
				"--exact",
			])
			.env(ENV_ENDPOINT, value)
			.status()
			.unwrap();
		assert!(
			status.success(),
			"{value}: the child did not see {expected}"
		);
	}
}

#[test]
fn the_environment_points_a_new_hub_at_this_machine_and_nowhere_else() {
	for_the_child_of_the_environment_tests();
}

#[tokio::test]
async fn the_environment_says_where_a_new_hub_points() {
	// Only ever run as the child of the test above, which named this machine's loopback, or
	// another host, for us alone. Nothing is asked of either here: what is asserted is where
	// the client was pointed.
	let Ok(value) = std::env::var(ENV_ENDPOINT) else {
		return;
	};
	let expected = endpoint_of(Some(&value));
	assert_eq!(
		Hub::new().unwrap().endpoint,
		expected,
		"the environment named {value}, and the client is pointed at {expected}"
	);
	// And where the value was another host, a request still goes only where the caller points:
	// to this machine's stand-in, as the tests themselves always do.
	if value == "https://example.com" {
		let stand_in = StandIn::answering(
			PUBLISHERS
				.iter()
				.map(|publisher| (listing_path(publisher), "[]".to_string()))
				.collect(),
		);
		let hits = Hub::at(&stand_in.base).unwrap().search("").await.unwrap();
		assert!(hits.is_empty());
		assert_eq!(
			stand_in.asked().len(),
			PUBLISHERS.len(),
			"{:?}",
			stand_in.asked()
		);
	}
}
