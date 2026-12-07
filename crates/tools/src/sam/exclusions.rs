//! `exclusions`: who is excluded from federal work as lines, and whether a record has
//! ended.

use serde_json::Value;

use super::{counted, iso_day, words};

/// Whether an exclusion record has ended.
pub(super) fn ended(row: &Value) -> Option<String> {
	row["exclusionActions"]["listOfActions"]
		.as_array()
		.into_iter()
		.flatten()
		.find_map(|action| {
			let when = words(action, "terminationDate");
			(!when.is_empty()).then(|| iso_day(&when))
		})
}

pub(super) fn exclusions(found: &Value, limit: usize) -> String {
	let rows: Vec<Value> = found["excludedEntity"]
		.as_array()
		.cloned()
		.unwrap_or_default();
	let active = rows.iter().filter(|row| ended(row).is_none()).count();
	let mut out = format!(
		"{} answered, {active} of them with no end recorded\n",
		counted(rows.len() as u64, "exclusion record", "exclusion records")
	);
	for (index, row) in rows.iter().take(limit).enumerate() {
		let details = &row["exclusionDetails"];
		let who = &row["exclusionIdentification"];
		let firm = words(who, "entityName");
		let name = if !firm.is_empty() {
			firm
		} else {
			[
				words(who, "prefix"),
				words(who, "firstName"),
				words(who, "middleName"),
				words(who, "lastName"),
				words(who, "suffix"),
			]
			.into_iter()
			.filter(|part| !part.is_empty())
			.collect::<Vec<_>>()
			.join(" ")
		};
		let from = row["exclusionActions"]["listOfActions"][0]["activateDate"]
			.as_str()
			.unwrap_or_default();
		let address = &row["exclusionPrimaryAddress"];
		out.push_str(&format!(
			"{}. {} · {} · {} · {} · {} · active from {} · {} · {}, {}\n",
			index + 1,
			name,
			words(details, "classificationType"),
			words(details, "exclusionType"),
			words(details, "exclusionProgram"),
			words(details, "excludingAgencyName"),
			iso_day(from),
			ended(row).map_or_else(
				|| "no end recorded".to_string(),
				|when| format!("ended {when}"),
			),
			words(address, "city"),
			words(address, "countryCode"),
		));
	}
	out.push_str(
		"SAM.gov's exclusions are one list of several, and a name found on none of them is not \
		 a clearance\n",
	);
	out
}
