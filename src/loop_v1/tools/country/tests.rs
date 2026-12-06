//! Tests for `country_profile`: how a country is found, how a profile is asked for and shown,
//! and what it says when the World Bank answers nothing it can show, from stand-in sources.

use super::countries::{fold, parse_list, resolve};
use super::indicators::{DEFAULT, grouped, indicators, scaled};
use super::*;
use crate::loop_v1::tools::http::standin;

const COUNTRIES: &str = r#"[
{"page":1,"pages":1,"per_page":"400","total":9},
[
{"id":"UKR","iso2Code":"UA","name":"Ukraine","region":{"id":"ECS","iso2code":"Z7","value":"Europe & Central Asia"},"incomeLevel":{"id":"UMC","iso2code":"XT","value":"Upper middle income"},"capitalCity":"Kyiv"},
{"id":"VNM","iso2Code":"VN","name":"Viet Nam","region":{"id":"EAS","iso2code":"4F","value":"East Asia & Pacific"},"incomeLevel":{"id":"LMC","iso2code":"XN","value":"Lower middle income"},"capitalCity":"Hanoi"},
{"id":"KOR","iso2Code":"KR","name":"Korea, Rep.","region":{"id":"EAS","iso2code":"4F","value":"East Asia & Pacific"},"incomeLevel":{"id":"HIC","iso2code":"XD","value":"High income"},"capitalCity":"Seoul"},
{"id":"PRK","iso2Code":"KP","name":"Korea, Dem. People's Rep.","region":{"id":"EAS","iso2code":"4F","value":"East Asia & Pacific"},"incomeLevel":{"id":"LIC","iso2code":"XM","value":"Low income"},"capitalCity":"Pyongyang"},
{"id":"USA","iso2Code":"US","name":"United States","region":{"id":"NAC","iso2code":"XU","value":"North America"},"incomeLevel":{"id":"HIC","iso2code":"XD","value":"High income"},"capitalCity":"Washington D.C."},
{"id":"GBR","iso2Code":"GB","name":"United Kingdom","region":{"id":"ECS","iso2code":"Z7","value":"Europe & Central Asia"},"incomeLevel":{"id":"HIC","iso2code":"XD","value":"High income"},"capitalCity":"London"},
{"id":"RUS","iso2Code":"RU","name":"Russian Federation","region":{"id":"ECS","iso2code":"Z7","value":"Europe & Central Asia"},"incomeLevel":{"id":"UMC","iso2code":"XT","value":"Upper middle income"},"capitalCity":"Moscow"},
{"id":"CIV","iso2Code":"CI","name":"Côte d'Ivoire","region":{"id":"SSF","iso2code":"ZG","value":"Sub-Saharan Africa"},"incomeLevel":{"id":"LMC","iso2code":"XN","value":"Lower middle income"},"capitalCity":"Yamoussoukro"},
{"id":"EUU","iso2Code":"","name":"Euro area","region":{"id":"","iso2code":"","value":""},"incomeLevel":{"id":"","iso2code":"","value":""},"capitalCity":""}
]]"#;

const POPULATION: &str = r#"[{"page":1,"pages":1,"per_page":"100","total":"6","lastupdated":"2026-07-01"},
[{"indicator":{"id":"SP.POP.TOTL","value":"Population, total"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2025","value":101300000.0,"unit":"","obs_status":"","decimal":0},
{"indicator":{"id":"SP.POP.TOTL","value":"Population, total"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2024","value":100984447.0,"unit":"","obs_status":"","decimal":0},
{"indicator":{"id":"SP.POP.TOTL","value":"Population, total"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2020","value":97462000.0,"unit":"","obs_status":"","decimal":1}]]"#;

const GDP: &str = r#"[{"page":1,"pages":1,"per_page":"100","total":"6","lastupdated":"2026-11-11"},
[{"indicator":{"id":"NY.GDP.MKTP.KD.ZG","value":"GDP growth (annual %)"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2025","value":6.2,"unit":"","obs_status":"","decimal":1},
{"indicator":{"id":"NY.GDP.MKTP.KD.ZG","value":"GDP growth (annual %)"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2024","value":null,"unit":"","obs_status":"","decimal":0}]]"#;

#[test]
fn a_country_is_found_by_code_by_name_and_by_a_name_the_source_does_not_use() {
	let list = parse_list(COUNTRIES.as_bytes()).expect("a list");
	let id = |wanted: &str| resolve(&list, wanted).map(|country| country.id).ok();
	assert_eq!(id("VNM"), Some("VNM".into()));
	assert_eq!(id("  vn "), Some("VNM".into()));
	assert_eq!(id("vietnam"), Some("VNM".into()));
	assert_eq!(id("Viet Nam"), Some("VNM".into()));
	assert_eq!(id("korea, rep."), Some("KOR".into()));
	assert_eq!(id("south korea"), Some("KOR".into()));
	assert_eq!(id("north korea"), Some("PRK".into()));
	assert_eq!(id("america"), Some("USA".into()));
	assert_eq!(id("russia"), Some("RUS".into()));
	assert_eq!(id("euro area"), Some("EUU".into()));
	assert_eq!(id("cote d'ivoire"), Some("CIV".into()));
	// One country holds every word asked, and no alias says which.
	assert_eq!(id("kingdom"), Some("GBR".into()));
	assert_eq!(id("russian"), Some("RUS".into()));
	// Two hold a word asked: refused, with both named.
	let said = resolve(&list, "united").expect_err("two");
	assert!(
		said.to_string().contains("United Kingdom (GBR)")
			&& said.to_string().contains("United States (USA)"),
		"{said}"
	);
	assert!(
		said.to_string()
			.contains("lists no one country by \"united\""),
		"{said}"
	);
	// Nothing holds it: the nearest names are offered.
	let said = resolve(&list, "tat").expect_err("none");
	assert!(
		said.to_string()
			.contains("the World Bank lists no country by \"tat\""),
		"{said}"
	);
	assert!(resolve(&list, "").is_err());
}

#[test]
fn names_fold_to_one_spelling() {
	assert_eq!(fold("Korea, Rep."), "korea rep");
	assert_eq!(fold("Côte d'Ivoire"), "cote divoire");
	assert_eq!(fold("Timor-Leste"), "timor leste");
	assert_eq!(fold("Türkiye, Dem. Rep."), "turkiye dem rep");
	assert_eq!(fold("  São   Tomé  and Principe "), "sao tome and principe");
	assert_eq!(fold("Bahamas, The"), "bahamas the");
}

#[tokio::test]
async fn a_profile_asks_each_indicator_and_shows_what_came() {
	let (base, seen) = standin::serve(vec![
		standin::route("/country", 200, "application/json", COUNTRIES),
		standin::route(
			"/country/VNM/indicator/SP.POP.TOTL",
			200,
			"application/json",
			POPULATION,
		),
		standin::route(
			"/country/VNM/indicator/NY.GDP.MKTP.KD.ZG",
			200,
			"application/json",
			GDP,
		),
		standin::route(
			"/country/VNM/indicator/XX.NOPE.XX",
			200,
			"application/json",
			r#"[{"message":[{"id":"120","key":"Invalid value","value":"The provided parameter value is not valid"}]}]"#,
		),
		standin::route(
			"/country/VNM/indicator/FP.CPI.TOTL.ZG",
			500,
			"text/plain",
			"later",
		),
	]);
	let endpoints = Endpoints { api: base.clone() };
	let args = CountryProfileArgs {
		country: "Vietnam".to_string(),
		indicators: Some(vec![
			"SP.POP.TOTL".to_string(),
			"ny.gdp.mktp.kd.zg".to_string(),
			"XX.NOPE.XX".to_string(),
			"FP.CPI.TOTL.ZG".to_string(),
			"SP.POP.TOTL ".to_string(),
		]),
		year: Some(2025),
	};
	let out = country_profile_in(&args, &endpoints)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.starts_with(
			"country_profile: Viet Nam · VNM · East Asia & Pacific · Lower middle income · asked "
		),
		"{out}"
	);
	assert!(
		out.contains("| indicator | 2020 | 2021 | 2022 | 2023 | 2024 | 2025 |\n"),
		"{out}"
	);
	assert!(
		out.contains(
			"| Population, total (`SP.POP.TOTL`) | 97.5 M |  |  |  | 101.0 M | 101.3 M |\n"
		),
		"{out}"
	);
	assert!(
		out.contains("| GDP growth (annual %) (`NY.GDP.MKTP.KD.ZG`) |  |  |  |  |  | 6.2 |\n"),
		"{out}"
	);
	assert!(
		out.contains("the World Bank knows no indicator `XX.NOPE.XX`\n"),
		"{out}"
	);
	assert!(out.contains("could not be read: FP.CPI.TOTL.ZG: "), "{out}");
	let seen = seen.lock().unwrap();
	assert!(
		seen.iter().any(|line| line.contains(
			"/country/VNM/indicator/SP.POP.TOTL?format=json&date=2020%3A2025&per_page=100"
		)),
		"{seen:?}"
	);
	// Asked once, though named twice.
	assert_eq!(
		seen.iter()
			.filter(|line| line.contains("/indicator/SP.POP.TOTL?"))
			.count(),
		1,
		"{seen:?}"
	);
}

#[tokio::test]
async fn what_the_source_does_not_know_says_what_to_do() {
	let (base, _seen) = standin::serve(vec![
		standin::route("/country", 200, "application/json", COUNTRIES),
		standin::route(
			"/country/VNM/indicator/XX.NOPE.XX",
			200,
			"application/json",
			r#"[{"message":[{"id":"120","key":"Invalid value","value":"no"}]}]"#,
		),
		standin::route(
			"/country/VNM/indicator/FP.CPI.TOTL.ZG",
			503,
			"text/plain",
			"later",
		),
	]);
	let endpoints = Endpoints { api: base.clone() };
	let profile =
		|country: &str, indicators: Vec<String>, year: Option<u16>| CountryProfileArgs {
			country: country.to_string(),
			indicators: Some(indicators),
			year,
		};
	let said = country_profile_in(
		&profile("Atlantis", vec!["SP.POP.TOTL".into()], None),
		&endpoints,
	)
	.await
	.expect_err("no such country");
	assert!(
		said.to_string()
			.contains("the World Bank lists no country by \"Atlantis\""),
		"{said}"
	);
	let said = country_profile_in(
		&profile("VNM", vec!["XX.NOPE.XX".into()], Some(2025)),
		&endpoints,
	)
	.await
	.expect_err("no such indicator");
	assert!(
		said.to_string()
			.contains("the World Bank knows no indicator named `XX.NOPE.XX`"),
		"{said}"
	);
	let said = country_profile_in(
		&profile("VNM", vec!["FP.CPI.TOTL.ZG".into()], Some(2025)),
		&endpoints,
	)
	.await
	.expect_err("a source down");
	assert!(
		said.to_string()
			.contains("it answered nothing for Viet Nam (VNM): FP.CPI.TOTL.ZG"),
		"{said}"
	);
	let said = country_profile_in(
		&profile("VNM", vec!["SP.POP.TOTL".into()], Some(1800)),
		&endpoints,
	)
	.await
	.expect_err("a year before the source began");
	assert!(
		said.to_string().starts_with("year must be 1960..="),
		"{said}"
	);
	let said = country_profile_in(
		&profile(
			"VNM",
			(0..MAX_INDICATORS + 1)
				.map(|at| format!("X{at}.Y"))
				.collect(),
			None,
		),
		&endpoints,
	)
	.await
	.expect_err("too many");
	assert!(
		said.to_string()
			.contains(&format!("ask for at most {MAX_INDICATORS} indicators")),
		"{said}"
	);
}

#[test]
fn values_are_scaled_by_their_size_and_their_unit() {
	assert_eq!(scaled(214_233_312_784.4, "GDP (current US$)"), "214.2 B");
	assert_eq!(
		scaled(690_445_995_589.3, "GDP, PPP (current international $)"),
		"690.4 B"
	);
	assert_eq!(scaled(101_300_000.0, "Population, total"), "101.3 M");
	assert_eq!(scaled(5_865.88, "GDP per capita (current US$)"), "5,865.9");
	assert_eq!(scaled(39.561, "Military expenditure (% of GDP)"), "39.6");
	assert_eq!(scaled(-28.76, "GDP growth (annual %)"), "-28.8");
	assert_eq!(scaled(1.5e13, "GDP (current US$)"), "15.00 T");
	assert_eq!(grouped(-1234567.25, 2), "-1,234,567.25");
	assert_eq!(grouped(999.0, 0), "999");
}

#[test]
fn indicators_are_codes_each_once() {
	let asked = indicators(&Some(vec![
		" sp.pop.totl ".to_string(),
		"SP.POP.TOTL".to_string(),
		"MS.MIL.XPND.GD.ZS".to_string(),
	]))
	.expect("codes");
	assert_eq!(asked, ["SP.POP.TOTL", "MS.MIL.XPND.GD.ZS"]);
	let said = indicators(&Some(vec!["bad code".to_string()])).expect_err("not a code");
	assert!(
		said.to_string().contains(
			"an indicator is a World Bank code, such as NY.GDP.MKTP.CD, not \"BAD CODE\""
		),
		"{said}"
	);
	assert_eq!(indicators(&None).expect("default"), DEFAULT);
	assert_eq!(indicators(&Some(Vec::new())).expect("default"), DEFAULT);
}

#[ignore = "makes real network requests"]
#[tokio::test]
async fn live_country_profile() {
	let args = CountryProfileArgs {
		country: "Vietnam".to_string(),
		indicators: None,
		year: None,
	};
	let out = country_profile_in(&args, &Endpoints::live())
		.await
		.expect("the real source answers");
	println!("{out}");
	let args = CountryProfileArgs {
		country: "USA".to_string(),
		indicators: Some(vec!["MS.MIL.XPND.CD".to_string()]),
		year: Some(2024),
	};
	let out = country_profile_in(&args, &Endpoints::live())
		.await
		.expect("the real source answers");
	println!("{out}");
}
