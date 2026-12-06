//! `named`: what is asked of SAM.gov for a registration, and a registration as lines.

use rig::tool::ToolExecutionError;
use serde_json::Value;

use super::{Request, counted, is_uei, iso_day, other, words};

/// A registration or an exclusion, by a UEI or by part of a name.
pub(super) fn named(
	path: &'static str,
	by_name: &'static str,
	asked: &str,
	what: &str,
	plural: &str,
	limit: usize,
) -> Result<Request, ToolExecutionError> {
	if asked.is_empty() {
		return Err(other(format!(
			"an {what} search needs a UEI or part of a name in query"
		)));
	}
	let upper = asked.to_ascii_uppercase();
	let (asked, by) = if is_uei(&upper) {
		(upper, "ueiSAM")
	} else {
		(asked.to_string(), by_name)
	};
	Ok(Request {
		path,
		query: vec![(by, asked.clone())],
		limit,
		said: format!("{plural} named {asked:?}"),
		title: format!("SAM.gov {plural} named {asked}"),
	})
}

pub(super) fn entities(found: &Value, limit: usize) -> String {
	let rows: Vec<Value> = found["entityData"].as_array().cloned().unwrap_or_default();
	let mut out = format!(
		"{} answered, the first {} shown\n",
		counted(rows.len() as u64, "registration", "registrations"),
		rows.len().min(limit)
	);
	for (index, row) in rows.iter().take(limit).enumerate() {
		let registration = &row["entityRegistration"];
		let address = &row["coreData"]["physicalAddress"];
		let trading = words(registration, "dbaName");
		let flagged = if words(registration, "exclusionStatusFlag") == "Y" {
			"an active exclusion is flagged"
		} else {
			"no active exclusion is flagged"
		};
		out.push_str(&format!(
			"{}. {}{} · UEI {} · CAGE {} · {}, registered {}, expires {} · for {} · {}, {} {}, \
			 {} · {}\n",
			index + 1,
			words(registration, "legalBusinessName"),
			if trading.is_empty() {
				String::new()
			} else {
				format!(" (trading as {trading})")
			},
			words(registration, "ueiSAM"),
			words(registration, "cageCode"),
			words(registration, "registrationStatus"),
			iso_day(&words(registration, "registrationDate")),
			iso_day(&words(registration, "registrationExpirationDate")),
			words(registration, "purposeOfRegistrationDesc"),
			words(address, "city"),
			words(address, "stateOrProvinceCode"),
			words(address, "zipCode"),
			words(address, "countryCode"),
			flagged,
		));
	}
	out
}

#[cfg(test)]
#[allow(
	clippy::await_holding_lock,
	reason = "every test takes its turn with the one installed file"
)]
mod tests {
	use super::super::tests::{NOW, STAMP, asked, at, keyed, opened, turn};
	use super::super::{SamLookupArgs, sam_lookup_in};
	use crate::loop_v1::{memory::reset_for_tests, tools::http::standin};

	const ENTITIES: &str = r#"{"entityData":[{"entityRegistration":{"ueiSAM":"ZQGGHJH74DW7","cageCode":"855J5","legalBusinessName":"INTERNATIONAL BUSINESS MACHINES CORPORATION","dbaName":null,"purposeOfRegistrationDesc":"All Awards","registrationStatus":"Active","registrationDate":"2018-07-24","registrationExpirationDate":"2027-08-10","exclusionStatusFlag":"N"},"coreData":{"physicalAddress":{"addressLine1":"1 New Orchard Road","city":"Armonk","stateOrProvinceCode":"NY","zipCode":"10504","countryCode":"USA"}}}]}"#;

	const EXCLUSIONS: &str = r#"{"totalRecords":2,"excludedEntity":[
{"exclusionDetails":{"classificationType":"Firm","exclusionType":"Ineligible (Proceedings Pending)","exclusionProgram":"Reciprocal","excludingAgencyCode":"DLA","excludingAgencyName":"DEFENSE LOGISTICS AGENCY"},"exclusionIdentification":{"ueiSAM":"KQKWLLDBMDL5","cageCode":null,"entityName":"TEST FUELS GMBH"},"exclusionActions":{"listOfActions":[{"activateDate":"03-13-2015","terminationDate":null,"terminationType":"Indefinite","recordStatus":"Active"}]},"exclusionPrimaryAddress":{"city":"Frankfurt am Main","countryCode":"DEU"}},
{"exclusionDetails":{"classificationType":"Individual","exclusionType":"Voluntary Exclusion","exclusionProgram":"Procurement","excludingAgencyCode":"NAVY","excludingAgencyName":"DEPARTMENT OF THE NAVY"},"exclusionIdentification":{"ueiSAM":null,"prefix":"Ms.","firstName":"A","middleName":null,"lastName":"PERSON"},"exclusionActions":{"listOfActions":[{"activateDate":"01-05-2020","terminationDate":"01-05-2023","terminationType":"Fixed Term","recordStatus":"Inactive"}]},"exclusionPrimaryAddress":{"city":"Naples","countryCode":"ITA"}}]}"#;

	#[tokio::test]
	async fn a_registration_and_an_exclusion_are_read_by_a_uei_or_by_a_name() {
		let _turn = turn();
		let (base, seen) = standin::serve(vec![
			standin::route(
				"/entity-information/v3/entities",
				200,
				"application/json",
				ENTITIES,
			),
			standin::route(
				"/entity-information/v4/exclusions",
				200,
				"application/json",
				EXCLUSIONS,
			),
		]);
		let (store, pool) = opened().await;
		let by_uei = SamLookupArgs {
			action: "entity".to_string(),
			query: Some("zqgghjh74dw7".to_string()),
			..Default::default()
		};
		let out = sam_lookup_in(&by_uei, &at(&base), &keyed(), store.clone(), NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"sam_lookup: registrations named \"ZQGGHJH74DW7\" · SAM.gov · asked {STAMP}"
			)
		);
		assert_eq!(lines[1], "1 registration answered, the first 1 shown");
		assert_eq!(
			lines[2],
			"1. INTERNATIONAL BUSINESS MACHINES CORPORATION · UEI ZQGGHJH74DW7 · CAGE 855J5 · \
			 Active, registered 2018-07-24, expires 2027-08-10 · for All Awards · Armonk, NY \
			 10504, USA · no active exclusion is flagged"
		);
		let by_name = SamLookupArgs {
			action: "exclusion".to_string(),
			query: Some("test fuels".to_string()),
			..Default::default()
		};
		let out = sam_lookup_in(&by_name, &at(&base), &keyed(), store.clone(), NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!("sam_lookup: exclusions named \"test fuels\" · SAM.gov · asked {STAMP}")
		);
		assert_eq!(
			lines[1],
			"2 exclusion records answered, 1 of them with no end recorded"
		);
		assert_eq!(
			lines[2],
			"1. TEST FUELS GMBH · Firm · Ineligible (Proceedings Pending) · Reciprocal · DEFENSE \
			 LOGISTICS AGENCY · active from 2015-03-13 · no end recorded · Frankfurt am Main, DEU"
		);
		assert_eq!(
			lines[3],
			"2. Ms. A PERSON · Individual · Voluntary Exclusion · Procurement · DEPARTMENT OF THE \
			 NAVY · active from 2020-01-05 · ended 2023-01-05 · Naples, ITA"
		);
		assert_eq!(
			lines[4],
			"SAM.gov's exclusions are one list of several, and a name found on none of them is \
			 not a clearance"
		);
		let requests = asked(&seen);
		assert!(
			requests[0].starts_with(
				"GET /entity-information/v3/entities?ueiSAM=ZQGGHJH74DW7&api_key=FAKESAMKEY0123456789 \
				 HTTP/1.1 | "
			) && requests[1].starts_with(
				"GET \
				 /entity-information/v4/exclusions?exclusionName=test+fuels&api_key=FAKESAMKEY0123456789 \
				 HTTP/1.1 | "
			),
			"{requests:?}"
		);
		// Within the day it is answered from the file.
		let again = sam_lookup_in(&by_name, &at(&base), &keyed(), store.clone(), NOW + 3_600)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			again.contains("no call spent")
				&& again.contains("2 exclusion records answered, 1 of them"),
			"{again}"
		);
		assert_eq!(asked(&seen).len(), 2);
		// A copy older than a day is not served: the kept one is backdated, and it is asked again.
		sqlx::query("UPDATE sources SET fetched_at = '2020-01-01T00:00:00Z'")
			.execute(&pool)
			.await
			.unwrap();
		let again = sam_lookup_in(&by_name, &at(&base), &keyed(), store, NOW + 90_000)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			// Two calls were made before this one.
			again.contains("call 3 of the 8 kept for a day here")
				&& !again.contains("no call spent"),
			"{again}"
		);
		assert_eq!(asked(&seen).len(), 3);
		reset_for_tests();
	}
}
