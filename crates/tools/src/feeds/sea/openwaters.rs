//! The Open Waters feed: the vessels in a box, one by its MMSI, and one vessel's track.

use rig::tool::ToolExecutionError;
use serde_json::Value;

use super::super::Endpoints;
use super::{Found, NO_COURSE, NO_SPEED, Point, Sea, Vessel, nav_status, rank, ship_type};
use crate::{dates, http, osint_lookup::under};

async fn openwaters(
	endpoints: &Endpoints,
	path: &str,
	query: &[(&str, String)],
) -> Result<Value, ToolExecutionError> {
	let mut url = under(&endpoints.openwaters, path)?;
	url.query_pairs_mut()
		.extend_pairs(query.iter().map(|(name, value)| (*name, value.as_str())));
	let answer = http::get(&url, "application/json", &[]).await?;
	if answer.status == 429 {
		return Err(ToolExecutionError::other(
			"Open Waters is limiting this address: it allows 120 requests a minute; wait a moment",
		));
	}
	http::json(&answer)
}

fn openwaters_vessel(feature: &Value) -> Vessel {
	let properties = &feature["properties"];
	let number = |key: &str| properties[key].as_f64().filter(|number| number.is_finite());
	let words = |key: &str| {
		properties[key]
			.as_str()
			.unwrap_or_default()
			.trim()
			.to_string()
	};
	let (lon, lat) = (
		feature["geometry"]["coordinates"][0].as_f64(),
		feature["geometry"]["coordinates"][1].as_f64(),
	);
	Vessel {
		mmsi: format!(
			"{:09}",
			properties["mmsi"]
				.as_u64()
				.or_else(|| feature["id"].as_u64())
				.unwrap_or(0)
		),
		name: words("name"),
		kind: match properties["kind"].as_str() {
			Some("aton") => "aid to navigation".to_string(),
			Some("base") => "base station".to_string(),
			Some("sar") => "search and rescue aircraft".to_string(),
			Some("gear") => "fishing gear".to_string(),
			_ => ship_type(properties["type"].as_i64()),
		},
		speed_kt: number("sog").filter(|kn| *kn < NO_SPEED),
		course: number("cog").filter(|degrees| *degrees < NO_COURSE),
		heading: number("heading").filter(|degrees| *degrees < NO_COURSE),
		status: nav_status(properties["nav_status"].as_i64()).to_string(),
		lat,
		lon,
		seen: dates::unix(&words("seen")),
		destination: words("destination"),
		draught_m: number("draught").filter(|metres| *metres > 0.0),
		flag: words("flag"),
		length_m: number("length").filter(|metres| *metres > 0.0),
	}
}

/// The credit lines a feed carries in its answer, each once.
fn attribution(value: &Value) -> Vec<String> {
	let mut lines: Vec<String> = value
		.as_object()
		.into_iter()
		.flatten()
		.filter_map(|(_, line)| line.as_str())
		.map(str::to_string)
		.collect();
	lines.sort();
	lines.dedup();
	lines
}

fn openwaters_ships(found: &Value) -> Vec<Vessel> {
	let mut ships: Vec<Vessel> = found["features"]
		.as_array()
		.into_iter()
		.flatten()
		.map(openwaters_vessel)
		.collect();
	rank(&mut ships);
	ships
}

pub(super) async fn openwaters_area(
	endpoints: &Endpoints,
	sea: &Sea,
	max_age: Option<&str>,
) -> Result<Found, ToolExecutionError> {
	let mut query = vec![(
		"bbox",
		format!("{},{},{},{}", sea.south, sea.west, sea.north, sea.east),
	)];
	if let Some(age) = max_age {
		query.push(("max_age", age.to_string()));
	}
	let found = openwaters(endpoints, "/vessels", &query).await?;
	Ok(Found::Ships {
		ships: openwaters_ships(&found),
		attribution: attribution(&found["attribution"]),
		within: None,
	})
}

pub(super) async fn openwaters_one(
	endpoints: &Endpoints,
	mmsi: &str,
) -> Result<Found, ToolExecutionError> {
	let found = openwaters(endpoints, "/vessels", &[("mmsi", mmsi.to_string())]).await?;
	// Only the vessel asked of, whatever else the feed's answer holds.
	let asked: u64 = mmsi.parse().unwrap_or(0);
	let mut ships: Vec<Vessel> = found["features"]
		.as_array()
		.into_iter()
		.flatten()
		.filter(|feature| {
			feature["properties"]["mmsi"]
				.as_u64()
				.or_else(|| feature["id"].as_u64())
				.is_some_and(|heard| heard == asked)
		})
		.map(openwaters_vessel)
		.collect();
	rank(&mut ships);
	Ok(Found::Ships {
		ships,
		attribution: attribution(&found["attribution"]),
		within: None,
	})
}

pub(super) async fn openwaters_track(
	endpoints: &Endpoints,
	mmsi: &str,
	span: i64,
	now: i64,
) -> Result<Found, ToolExecutionError> {
	let found = openwaters(
		endpoints,
		&format!("/vessels/{mmsi}/track"),
		&[
			("from", dates::stamp(now - span)),
			("limit", "1000".to_string()),
		],
	)
	.await?;
	let points: Vec<Point> = found["geometry"]["coordinates"]
		.as_array()
		.into_iter()
		.flatten()
		.enumerate()
		.filter_map(|(index, at)| {
			Some(Point {
				lat: at[1].as_f64()?,
				lon: at[0].as_f64()?,
				seen: found["properties"]["times"][index]
					.as_str()
					.and_then(dates::unix)?,
				speed_kt: found["properties"]["sog"][index]
					.as_f64()
					.filter(|kn| *kn < NO_SPEED),
				course: found["properties"]["cog"][index]
					.as_f64()
					.filter(|degrees| *degrees < NO_COURSE),
			})
		})
		.collect();
	let cut = if found["properties"]["truncated"].as_bool() == Some(true) {
		", and cut to the newest 1,000"
	} else {
		""
	};
	Ok(Found::Track {
		name: found["properties"]["name"]
			.as_str()
			.unwrap_or_default()
			.trim()
			.to_string(),
		mmsi: mmsi.to_string(),
		points,
		attribution: attribution(&found["attribution"]),
		note: Some(format!(
			"the feed kept the positions that hold the path, at least {} m off the line through \
			 those it kept{cut}",
			found["properties"]["tolerance_m"].as_i64().unwrap_or(0)
		)),
	})
}
