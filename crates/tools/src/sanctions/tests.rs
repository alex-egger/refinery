//! Tests for `sanctions_check`: how names are folded and compared, how the two lists are read,
//! and what a check says, from stand-in sources and a scratch directory of the day's copies.

use refinery_base::paths::CanonicalizeExt;
use std::path::PathBuf;

use super::lists::{sdn, un};
use super::names::{Fit, Folded, allowed, compare, fold, near};
use super::*;
use crate::http::standin::{self, Seen};

const SDN: &str = r#"<?xml version="1.0"?><sdnList xmlns="https://sanctionslistservice.ofac.treas.gov/x">
<publshInformation><Publish_Date>12/02/2026</Publish_Date><Record_Count>4</Record_Count></publshInformation>
<sdnEntry><uid>36</uid><lastName>AEROCARIBBEAN AIRLINES</lastName><sdnType>Entity</sdnType>
<programList><program>CUBA</program></programList>
<akaList><aka><uid>12</uid><type>a.k.a.</type><category>strong</category><lastName>AERO-CARIBBEAN</lastName></aka></akaList>
<addressList><address><uid>25</uid><city>Havana</city><country>Cuba</country></address></addressList></sdnEntry>
<sdnEntry><uid>2674</uid><firstName>Abu</firstName><lastName>ABBAS</lastName><title>Director of PALESTINE LIBERATION FRONT</title><sdnType>Individual</sdnType><programList><program>SDGT</program></programList>
<akaList><aka><uid>1795</uid><type>a.k.a.</type><category>strong</category><lastName>ZAYDAN</lastName><firstName>Muhammad</firstName></aka></akaList>
<dateOfBirthList><dateOfBirthItem><uid>1000</uid><dateOfBirth>10 Dec 1948</dateOfBirth><mainEntry>true</mainEntry></dateOfBirthItem></dateOfBirthList></sdnEntry>
<sdnEntry><uid>17343</uid><lastName>AEROFLOT RUSSIAN AIRLINES</lastName><sdnType>Entity</sdnType><programList><program>RUSSIA-EO14024</program><program>UKRAINE-EO14024</program></programList><akaList><aka><type>a.k.a.</type><lastName>AEROFLOT</lastName></aka></akaList></sdnEntry>
<sdnEntry><uid>99999</uid><lastName>GAZPROMBANK OPEN JOINT STOCK COMPANY</lastName><sdnType>Entity</sdnType></sdnEntry>
</sdnList>"#;

const UN: &str = r#"<?xml version="1.0" encoding="UTF-8"?><CONSOLIDATED_LIST dateGenerated="2026-12-05T00:00:02.286Z">
<INDIVIDUALS><INDIVIDUAL><DATAID>111497</DATAID><FIRST_NAME>AMIN</FIRST_NAME><SECOND_NAME>MUHAMMAD UL HAQ</SECOND_NAME><UN_LIST_TYPE>Al-Qaida</UN_LIST_TYPE><REFERENCE_NUMBER>QDi.002</REFERENCE_NUMBER><LISTED_ON>2001-01-25</LISTED_ON><NATIONALITY><VALUE>Afghanistan</VALUE></NATIONALITY><INDIVIDUAL_ALIAS><QUALITY>Good</QUALITY><ALIAS_NAME>Al-Haq, Amin</ALIAS_NAME></INDIVIDUAL_ALIAS><INDIVIDUAL_DATE_OF_BIRTH><TYPE_OF_DATE>EXACT</TYPE_OF_DATE><DATE>1969-06-01</DATE></INDIVIDUAL_DATE_OF_BIRTH></INDIVIDUAL></INDIVIDUALS>
<ENTITIES><ENTITY><DATAID>6908402</DATAID><FIRST_NAME>ADF</FIRST_NAME><UN_LIST_TYPE>DRC</UN_LIST_TYPE><REFERENCE_NUMBER>CDe.001</REFERENCE_NUMBER><LISTED_ON>2014-06-30</LISTED_ON><ENT_ALIAS><ALIAS_NAME>ALLIED DEMOCRATIC FORCES</ALIAS_NAME></ENT_ALIAS></ENTITY>
<ENTITY><DATAID>1</DATAID><FIRST_NAME>AEROFLOT RUSSIAN AIRLINES</FIRST_NAME><REFERENCE_NUMBER>AE.001</REFERENCE_NUMBER><LISTED_ON>2022-03-15</LISTED_ON></ENTITY></ENTITIES>
</CONSOLIDATED_LIST>"#;

/// A directory of this test's own, removed when it ends.
struct Scratch(PathBuf);

impl Scratch {
	fn new(tag: &str) -> Self {
		let path = std::env::temp_dir().join(format!(
			"refinery-sanctions-{tag}-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let _ = std::fs::remove_dir_all(&path);
		std::fs::create_dir_all(&path).unwrap();
		// The system's own path for it, without Windows' verbatim prefix: a workspace is compared
		// canonicalized.
		Self(path.canonicalize_plain().unwrap())
	}

	/// A list written as if it had been kept `days` ago.
	fn kept(&self, file: &str, text: &str, days: u64) {
		let path = self.0.join(file);
		std::fs::write(&path, text).unwrap();
		let then = std::time::SystemTime::now() - Duration::from_secs(86_400 * days);
		std::fs::File::options()
			.write(true)
			.open(&path)
			.unwrap()
			.set_modified(then)
			.unwrap();
	}

	fn has(&self, file: &str) -> bool {
		self.0.join(file).exists()
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

fn sources(sdn: &str, un: &str) -> (Endpoints, Seen) {
	let (base, seen) = standin::serve(vec![
		standin::route("/sdn.xml", 200, "text/xml", sdn),
		standin::route("/un.xml", 200, "application/xml", un),
		standin::route("/down.xml", 503, "text/plain", "later"),
		standin::route("/torn.xml", 200, "text/xml", "<sdnList><sdnEntry>"),
	]);
	(
		Endpoints {
			sdn: format!("{base}/sdn.xml"),
			un: format!("{base}/un.xml"),
		},
		seen,
	)
}

fn sibling(url: &str, path: &str) -> String {
	format!(
		"{}{path}",
		url::Url::parse(url).unwrap().origin().ascii_serialization()
	)
}

fn ask(name: &str) -> SanctionsCheckArgs {
	SanctionsCheckArgs {
		name: name.to_string(),
	}
}

#[test]
fn a_name_is_folded_and_compared_by_words_letters_and_a_persons_own_two() {
	assert_eq!(
		fold("  Aero-Caribbean   AIRLINES! "),
		"aero caribbean airlines"
	);
	assert_eq!(fold("Société Générale & Co."), "societe generale and co");
	assert_eq!(fold("Žižkov Škoda č. 4"), "zizkov skoda c 4");
	assert_eq!(Folded::new("Ivan IVANOV").letters, "ivanivanov");
	let asked = Folded::new("Ivan Ivanov");
	assert_eq!(
		compare(&asked, &Folded::new("IVANOV, Ivan"), None),
		Some(Fit::Match)
	);
	assert_eq!(
		compare(&asked, &Folded::new("Ivan Ivanova"), None),
		Some(Fit::Possible(3))
	);
	assert_eq!(compare(&asked, &Folded::new("Ivan Petrov"), None), None);
	assert_eq!(
		compare(
			&Folded::new("Gazprom"),
			&Folded::new("GAZPROMBANK OPEN JOINT STOCK COMPANY"),
			None
		),
		Some(Fit::Possible(2))
	);
	assert_eq!(
		compare(&Folded::new("Bank"), &Folded::new("BANK ROSII"), None),
		None
	);
	// A person: the family name the same, the given name one letter off.
	assert_eq!(
		compare(
			&Folded::new("Abu Abas"),
			&Folded::new("ABBAS, Abu"),
			Some(("abbas", "abu"))
		),
		Some(Fit::Possible(2))
	);
	assert_eq!(
		compare(&Folded::new("Abu Abas"), &Folded::new("ABBAS, Abu"), None),
		None,
		"without the division it is only letters"
	);
	assert_eq!(allowed(4), 0);
	assert_eq!(allowed(12), 2);
	assert!(near("abbas", "abas"));
	assert!(!near("bank", "bonk"));
	assert!(Folded::new("!!!").is_empty());
}

#[test]
fn the_two_lists_are_read_from_their_shapes() {
	let ofac = sdn(SDN).unwrap();
	assert_eq!(
		(ofac.name, ofac.published.as_str(), ofac.entries.len()),
		("OFAC SDN", "2026-12-02", 4)
	);
	let entry = &ofac.entries[0];
	assert_eq!(entry.name, "AEROCARIBBEAN AIRLINES");
	assert_eq!(entry.aliases, ["AERO-CARIBBEAN"]);
	assert_eq!(
		entry.said,
		"Entity · a.k.a. AERO-CARIBBEAN · program: CUBA · address: Havana, Cuba · uid 36"
	);
	let entry = &ofac.entries[1];
	assert_eq!(entry.name, "ABBAS, Abu");
	assert_eq!(entry.family, Some(("abbas".to_string(), "abu".to_string())));
	assert_eq!(
		entry.said,
		"Individual · title: Director of PALESTINE LIBERATION FRONT · a.k.a. ZAYDAN, Muhammad · program: SDGT · born 10 Dec 1948 · uid 2674"
	);
	assert_eq!(
		ofac.entries[2].said,
		"Entity · a.k.a. AEROFLOT · program: RUSSIA-EO14024, UKRAINE-EO14024 · uid 17343"
	);

	let united = un(UN).unwrap();
	assert_eq!(
		(united.name, united.published.as_str(), united.entries.len()),
		("UN consolidated list", "2026-12-05", 3)
	);
	assert_eq!(united.entries[0].name, "AMIN MUHAMMAD UL HAQ");
	assert_eq!(united.entries[0].aliases, ["Al-Haq, Amin"]);
	assert_eq!(
		united.entries[0].said,
		"Individual · listed 2001-01-25 · reference number QDi.002 · list: Al-Qaida · born 1969-06-01 · nationality: Afghanistan · a.k.a. Al-Haq, Amin"
	);
	assert_eq!(
		united.entries[1].said,
		"Entity · listed 2014-06-30 · reference number CDe.001 · list: DRC · a.k.a. ALLIED DEMOCRATIC FORCES"
	);

	// A list that is cut short is refused, not read as whole.
	assert!(sdn("<sdnList><sdnEntry>").is_err());
	assert_eq!(
		sdn("<html>Not found</html>").unwrap().entries.len(),
		0,
		"a page that is not a list has no entries"
	);
}

#[tokio::test]
async fn a_check_answers_match_possible_match_or_none_and_names_the_lists() {
	let (endpoints, seen) = sources(SDN, UN);
	let dir = Scratch::new("fresh");
	dir.kept("sdn.xml", SDN, 0);
	dir.kept("un.xml", UN, 0);
	let found =
		sanctions_check_in(&ask("Aeroflot Russian Airlines"), &endpoints, Some(&dir.0))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
	assert!(
			found.starts_with(
				"sanctions_check: \"Aeroflot Russian Airlines\" · OFAC SDN (published 2026-12-02, 4 entries) and the UN consolidated list (published 2026-12-05, 3 entries) · asked 20"
			),
			"{found}"
		);
	assert!(
			found.contains(
				"match · OFAC SDN:\n  AEROFLOT RUSSIAN AIRLINES · Entity · a.k.a. AEROFLOT · program: RUSSIA-EO14024, UKRAINE-EO14024 · uid 17343\nmatch · UN consolidated list:\n  AEROFLOT RUSSIAN AIRLINES · Entity · listed 2022-03-15 · reference number AE.001\n2 match(es), 0 possible match(es) · checked: the OFAC SDN list and the UN Security Council consolidated list · not checked: the EU's, the UK's and every other list\n"
			),
			"{found}"
		);
	assert!(
			found.contains(
				"no match is not a clearance: the lists change by the day, a name is not an identity, and other lists are kept elsewhere\nurls: http://127.0.0.1:"
			) && found.ends_with("/un.xml\n"),
			"{found}"
		);
	// The day's copies were read; nothing was asked of the sources.
	assert!(
		seen.lock().unwrap().is_empty(),
		"a fresh copy is not downloaded again"
	);

	// An alternate name is a match, and the answer says which name it was.
	let found = sanctions_check_in(&ask("aero caribbean"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(
			found.contains(
				"match · OFAC SDN:\n  AEROCARIBBEAN AIRLINES (as AERO-CARIBBEAN) · Entity · a.k.a. AERO-CARIBBEAN · program: CUBA"
			),
			"{found}"
		);
	// A person in another order, and one letter off.
	let found = sanctions_check_in(&ask("Abu Abbas"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(
		found.contains("match · OFAC SDN:\n  ABBAS, Abu · Individual"),
		"{found}"
	);
	let found = sanctions_check_in(&ask("Abu Abas"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(
		found.contains("possible match · OFAC SDN:\n  ABBAS, Abu · Individual"),
		"{found}"
	);
	// One word inside another, and a letter off a long name.
	let found = sanctions_check_in(&ask("Gazprom"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(
		found.contains(
			"possible match · OFAC SDN:\n  GAZPROMBANK OPEN JOINT STOCK COMPANY · Entity · uid 99999"
		),
		"{found}"
	);
	let found = sanctions_check_in(&ask("Aeroflot Russian Airline"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(
		found.contains("0 match(es), 2 possible match(es)"),
		"{found}"
	);
	// Nothing, said as nothing, and never as cleared.
	let found = sanctions_check_in(&ask("Nobody In Particular"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(
		found
			.contains("match: none · possible match: none\n0 match(es), 0 possible match(es)"),
		"{found}"
	);
	assert!(
		!found.to_lowercase().contains("cleared"),
		"it says only that it does not clear"
	);
	let long = "x".repeat(201);
	for bad in ["a", "", "   ", "!!!", long.as_str()] {
		assert!(
			sanctions_check_in(&ask(bad), &endpoints, Some(&dir.0))
				.await
				.is_err(),
			"{bad:?}"
		);
	}
}

#[tokio::test]
async fn a_list_is_downloaded_once_kept_and_an_old_copy_answers_when_the_download_fails() {
	// No copy: both are downloaded, and written under the cache.
	let (endpoints, seen) = sources(SDN, UN);
	let dir = Scratch::new("download");
	assert!(!dir.has("sdn.xml"));
	sanctions_check_in(&ask("Aeroflot"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(dir.has("sdn.xml") && dir.has("un.xml"), "kept for the day");
	assert_eq!(seen.lock().unwrap().len(), 2);
	sanctions_check_in(&ask("Aeroflot"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert_eq!(seen.lock().unwrap().len(), 2, "the day's copy is read");

	// A copy two days old, and the source down: the old copy answers, and the answer says so.
	let dir = Scratch::new("stale");
	dir.kept("sdn.xml", SDN, 2);
	dir.kept("un.xml", UN, 0);
	let mut down = endpoints.clone();
	down.sdn = sibling(&endpoints.sdn, "/down.xml");
	let found = sanctions_check_in(&ask("Aeroflot"), &down, Some(&dir.0))
		.await
		.unwrap();
	assert!(
		found.contains("OFAC SDN (published 2026-12-02, 4 entries, a copy older than a day)"),
		"{found}"
	);
	assert!(
		found.contains(
			"a copy older than a day was read, because today's download failed: ask again later\n"
		),
		"{found}"
	);
	assert_eq!(
		std::fs::read_to_string(dir.0.join("sdn.xml")).unwrap(),
		SDN,
		"the old copy is not replaced"
	);

	// No copy and the source down: the call fails with the source's own words.
	let dir = Scratch::new("down");
	let said = sanctions_check_in(&ask("Aeroflot"), &down, Some(&dir.0))
		.await
		.unwrap_err();
	assert!(
		said.to_string().contains("127.0.0.1 answered 503: later"),
		"{said}"
	);
	// A list that is cut short is refused and not kept.
	let mut torn = endpoints.clone();
	torn.sdn = sibling(&endpoints.sdn, "/torn.xml");
	let dir = Scratch::new("torn");
	assert!(
		sanctions_check_in(&ask("Aeroflot"), &torn, Some(&dir.0))
			.await
			.is_err()
	);
	assert!(
		!dir.has("sdn.xml"),
		"a download is kept only once it reads whole"
	);
}

/// Live smoke, run by hand, with no key:
/// `cargo test --locked -- --ignored live_`
#[tokio::test]
#[ignore = "downloads the real lists, 30 MB"]
async fn live_check_against_the_published_lists() {
	let endpoints = Endpoints::live();
	let started = std::time::Instant::now();
	let first =
		sanctions_check_in(&ask("Islamic Revolutionary Guard Corps"), &endpoints, None)
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- first call, {:?}\n{first}", started.elapsed());
	let started = std::time::Instant::now();
	for name in ["AERO-CARIBBEAN", "Abbass, Abu", "Nobody In Particular"] {
		let found = sanctions_check_in(&ask(name), &endpoints, None)
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- {name}\n{found}");
	}
	eprintln!("--- three more calls: {:?}", started.elapsed());
}

/// The published list is thirty megabytes long and carries entries with nothing in them.
/// Its publish date is read from the start, where the text is cut on purpose.
#[test]
fn the_publish_date_is_read_from_the_start_of_a_long_list() {
	let head = SDN.split("<sdnEntry>").next().unwrap();
	let filler = "<sdnEntry><uid>7</uid><lastName>FILLER ENTITY</lastName><sdnType>Entity</sdnType></sdnEntry>";
	let long = format!(
		"{head}  <sdnEntry>\n  </sdnEntry>{}{}</sdnList>",
		filler.repeat(60),
		"<sdnEntry><uid>8</uid><lastName>LAST ONE</lastName><sdnType>Entity</sdnType></sdnEntry>"
	);
	assert!(long.len() > 3_000);
	let list = sdn(&long).unwrap();
	assert_eq!(list.published, "2026-12-02");
	let names: Vec<&str> = list
		.entries
		.iter()
		.map(|entry| entry.name.as_str())
		.collect();
	assert_eq!(names.len(), 61, "{names:?}");
	assert!(names[..60].iter().all(|name| name.contains("FILLER")));
	assert!(names[60].contains("LAST ONE"), "{}", names[60]);
}
