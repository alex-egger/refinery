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
mod tests;
