//! `country_profile`: a country's public indicators from the World Bank.
//!
//! Each indicator is asked for in its own request, and the answer shows six years with the year
//! each value was measured. An indicator that has stopped is shown as stopped, never as zero. A
//! country is found by its name as the World Bank writes it, by a name it does not, or by either
//! of its codes.
//!
//! One concern a file, under this one: `countries`, every country the World Bank lists and how
//! the one asked for is found, and `indicators`, what one indicator answered and how it is shown.

use futures::future;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::memory::now;

mod countries;
mod indicators;

#[cfg(test)]
mod tests;

use countries::{list, resolve};
use indicators::{Read, indicators, read, scaled, this_year};

/// How many years one profile shows.
const YEARS: u16 = 6;
/// The most indicators one profile asks for.
const MAX_INDICATORS: usize = 20;
/// The first year the World Bank has anything for.
const FIRST_YEAR: u16 = 1960;
#[derive(Debug, Clone, Deserialize)]
pub struct CountryProfileArgs {
	/// A country's name, or its three- or two-letter code, such as `VNM` or `VN`.
	pub country: String,
	/// World Bank indicator codes, such as `NY.GDP.MKTP.CD`. A default set when omitted.
	#[serde(default)]
	pub indicators: Option<Vec<String>>,
	/// The last year wanted. This year when omitted.
	#[serde(default)]
	pub year: Option<u16>,
}

pub struct CountryProfile;

impl Tool for CountryProfile {
	const NAME: &'static str = "country_profile";
	type Error = ToolExecutionError;
	type Args = CountryProfileArgs;
	type Output = String;

	fn description(&self) -> String {
		"A country's public indicators from the World Bank, six years of each with the year every value was measured: population, GDP, prices, trade and military expenditure, or the indicators named by their codes. A country is found by its name or by its three-letter code."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["country"],"properties":{
			"country":{"type":"string","description":"A country's name, or its three-letter code such as VNM"},
			"indicators":{"type":"array","items":{"type":"string"},"description":"World Bank indicator codes, such as NY.GDP.MKTP.CD; a default set when omitted"},
			"year":{"type":"integer","description":"The last year wanted; this year when omitted"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		country_profile_in(&args, &Endpoints::live()).await
	}
}

/// Where the source is asked. The real one; a test gives its own.
pub(crate) struct Endpoints {
	pub api: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			api: "https://api.worldbank.org/v2".to_string(),
		}
	}
}
pub(crate) async fn country_profile_in(
	args: &CountryProfileArgs,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let countries = list(endpoints).await?;
	let country = resolve(&countries, &args.country)?;
	let year = args.year.unwrap_or_else(this_year);
	if !(FIRST_YEAR..=this_year()).contains(&year) {
		return Err(ToolExecutionError::other(format!(
			"year must be {FIRST_YEAR}..={}, not {year}",
			this_year()
		)));
	}
	let from = year.saturating_sub(YEARS - 1);
	let codes = indicators(&args.indicators)?;
	let read = future::join_all(
		codes
			.iter()
			.map(|code| read(endpoints, &country.id, code, from, year)),
	)
	.await;
	let (mut rows, mut unknown, mut failed) = (Vec::new(), Vec::new(), Vec::new());
	for (code, answer) in codes.iter().zip(read) {
		match answer {
			Ok(read) if read.name.is_some() => rows.push(read),
			Ok(_) => unknown.push(code.clone()),
			Err(error) => failed.push(format!("{code}: {error}")),
		}
	}
	if rows.is_empty() {
		// Nothing can be shown, so everything that went wrong is said.
		let mut said = Vec::new();
		if !unknown.is_empty() {
			said.push(format!(
				"the World Bank knows no indicator named {}",
				unknown
					.iter()
					.map(|code| format!("`{code}`"))
					.collect::<Vec<_>>()
					.join(", ")
			));
		}
		if !failed.is_empty() {
			said.push(format!(
				"it answered nothing for {} ({}): {}",
				country.name,
				country.id,
				failed.join("; ")
			));
		}
		return Err(ToolExecutionError::other(said.join("; and ")));
	}

	let mut out = format!(
		"country_profile: {} · {} · {} · {} · asked {} · World Bank\n",
		country.name,
		country.id,
		if country.region.value.is_empty() {
			"an aggregate"
		} else {
			country.region.value.as_str()
		},
		if country.income.value.is_empty() {
			"no income group"
		} else {
			country.income.value.as_str()
		},
		now()
	);
	out.push_str(&format!(
		"{from}–{year}, each value in the year it was measured\n"
	));
	out.push_str("| indicator |");
	for year in from..=year {
		out.push_str(&format!(" {year} |"));
	}
	out.push_str("\n|---|");
	for _ in from..=year {
		out.push_str("---:|");
	}
	out.push('\n');
	for row in &rows {
		let name = row.name.as_deref().unwrap_or(&row.code);
		out.push_str(&format!("| {name} (`{}`) |", row.code));
		for (_, value) in &row.years {
			out.push_str(&format!(
				" {} |",
				value.map(|value| scaled(value, name)).unwrap_or_default()
			));
		}
		out.push('\n');
	}
	// The newest year any of these has a value for: an indicator that stopped before it is
	// named with its last year, and so is a window that runs past every value.
	let newest_of = |row: &Read| {
		row.years
			.iter()
			.rev()
			.find_map(|(year, value)| value.is_some().then_some(*year))
	};
	let latest = rows.iter().filter_map(newest_of).max();
	for row in &rows {
		if newest_of(row).is_some_and(|newest| Some(newest) != latest) {
			out.push_str(&format!(
				"{}: nothing in this window after {}\n",
				row.name.as_deref().unwrap_or(&row.code),
				newest_of(row).unwrap_or_default()
			));
		}
	}
	if latest.is_some_and(|latest| latest != year) {
		out.push_str(&format!(
			"the newest year any of these has a value for is {}\n",
			latest.unwrap_or_default()
		));
	}
	// The date most were last updated on, and the rest.
	let mut dates: Vec<(String, usize)> = Vec::new();
	for row in rows.iter().filter(|row| !row.updated.is_empty()) {
		match dates.iter_mut().find(|(date, _)| *date == row.updated) {
			Some(found) => found.1 += 1,
			None => dates.push((row.updated.clone(), 1)),
		}
	}
	if !dates.is_empty() {
		dates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
		out.push_str(&format!("World Bank's last update: {}", dates[0].0));
		if dates.len() > 1 {
			let others: usize = dates[1..].iter().map(|(_, count)| count).sum();
			out.push_str(&format!(
				" ({} of {} indicators) · also {}",
				dates[0].1,
				dates[0].1 + others,
				dates[1..]
					.iter()
					.map(|(date, count)| format!("{date} ({count})"))
					.collect::<Vec<_>>()
					.join(", ")
			));
		}
		out.push('\n');
	}
	for code in &unknown {
		out.push_str(&format!("the World Bank knows no indicator `{code}`\n"));
	}
	for line in &failed {
		out.push_str(&format!("could not be read: {line}\n"));
	}
	out.push_str("a value is the World Bank's as of each indicator's last update; annual values only. Aggregates (a region or an income group) answer under their own codes, such as EUU or WLD; every indicator's code is at https://data.worldbank.org/indicator\n");
	Ok(out)
}
