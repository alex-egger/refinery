//! The Digitraffic feed, for the Baltic: positions in a circle, one vessel's own record, and
//! the day's names.

use std::{collections::HashMap, sync::Arc, time::Duration};

use rig::tool::ToolExecutionError;
use serde_json::Value;

use super::super::{DAY, Endpoints};
use super::{
	Found, NO_COURSE, NO_SPEED, Point, Sea, Vessel, nav_status, rank, ship_type, spelled,
};
use crate::{http, osint_lookup::under};

/// What Digitraffic is told this program is, as it asks every caller to say.
const DIGITRAFFIC_USER: &str = "refinery/1 (an open-source agent harness)";

/// How long Digitraffic's list of vessel names is held for, in this process.
const NAMES_FRESH: Duration = Duration::from_secs(3_600);

/// A vessel a feed last heard this long ago is still shown when no `max_age` is given.
const HEARD_WITHIN: i64 = 1_800;

async fn digitraffic(
	endpoints: &Endpoints,
	path: &str,
	query: &[(&str, String)],
) -> Result<Value, ToolExecutionError> {
	let mut url = under(&endpoints.digitraffic, path)?;
	url.query_pairs_mut()
		.extend_pairs(query.iter().map(|(name, value)| (*name, value.as_str())));
	let answer = http::get(
		&url,
		"application/json",
		&[("digitraffic-user", DIGITRAFFIC_USER)],
	)
	.await?;
	if answer.status == 429 {
		return Err(ToolExecutionError::other(
			"Digitraffic is limiting this address; wait a moment",
		));
	}
	http::json(&answer)
}

/// Digitraffic's names for the vessels it heard today, read once an hour.
async fn names(
	endpoints: &Endpoints,
) -> Result<Arc<HashMap<i64, Vessel>>, ToolExecutionError> {
	let url = under(&endpoints.digitraffic, "/vessels")?;
	let body = http::daily_with(
		&url,
		"application/json",
		http::CAP,
		NAMES_FRESH,
		&[("digitraffic-user", DIGITRAFFIC_USER)],
	)
	.await?;
	let found: Value = serde_json::from_slice(&body).map_err(|_| {
		ToolExecutionError::other(
			"Digitraffic's list of vessels is not the JSON it was asked for",
		)
	})?;
	let mut names = HashMap::new();
	for vessel in found.as_array().into_iter().flatten() {
		let Some(mmsi) = vessel["mmsi"].as_i64() else {
			continue;
		};
		let words = |key: &str| vessel[key].as_str().unwrap_or_default().trim().to_string();
		names.insert(
			mmsi,
			Vessel {
				mmsi: mmsi.to_string(),
				name: words("name"),
				kind: ship_type(vessel["shipType"].as_i64()),
				destination: words("destination"),
				draught_m: vessel["draught"].as_f64().filter(|metres| *metres > 0.0),
				..Vessel::default()
			},
		);
	}
	Ok(Arc::new(names))
}

fn digitraffic_point(feature: &Value) -> Option<Point> {
	let properties = &feature["properties"];
	Some(Point {
		lat: feature["geometry"]["coordinates"][1].as_f64()?,
		lon: feature["geometry"]["coordinates"][0].as_f64()?,
		seen: properties["timestampExternal"].as_i64()? / 1_000,
		speed_kt: properties["sog"].as_f64().filter(|kn| *kn < NO_SPEED),
		course: properties["cog"]
			.as_f64()
			.filter(|degrees| *degrees < NO_COURSE),
	})
}

/// A vessel from one of Digitraffic's position reports, named as its list of vessels knows it.
fn digitraffic_vessel(feature: &Value, known: Option<&Vessel>) -> Option<Vessel> {
	let point = digitraffic_point(feature)?;
	let properties = &feature["properties"];
	Some(Vessel {
		mmsi: format!("{:09}", feature["mmsi"].as_u64()?),
		name: known.map(|known| known.name.clone()).unwrap_or_default(),
		kind: known.map(|known| known.kind.clone()).unwrap_or_default(),
		speed_kt: point.speed_kt,
		course: point.course,
		heading: properties["heading"]
			.as_f64()
			.filter(|degrees| *degrees < NO_COURSE),
		status: nav_status(properties["navStat"].as_i64()).to_string(),
		lat: Some(point.lat),
		lon: Some(point.lon),
		seen: Some(point.seen),
		destination: known
			.map(|known| known.destination.clone())
			.unwrap_or_default(),
		draught_m: known.and_then(|known| known.draught_m),
		flag: String::new(),
		length_m: None,
	})
}

pub(super) async fn digitraffic_area(
	endpoints: &Endpoints,
	sea: &Sea,
	max_age: Option<i64>,
	now: i64,
) -> Result<Found, ToolExecutionError> {
	let (latitude, longitude, radius) = sea.circle();
	let found = digitraffic(
		endpoints,
		"/locations",
		&[
			("latitude", format!("{latitude:.4}")),
			("longitude", format!("{longitude:.4}")),
			("radius", format!("{radius:.1}")),
		],
	)
	.await?;
	let names = names(endpoints).await?;
	let within = max_age.unwrap_or(HEARD_WITHIN);
	let mut ships: Vec<Vessel> = found["features"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|feature| {
			digitraffic_vessel(
				feature,
				feature["mmsi"].as_i64().and_then(|mmsi| names.get(&mmsi)),
			)
		})
		.filter(|ship| {
			// The circle is wider than the box at its corners.
			ship.lat
				.is_some_and(|lat| ship.lon.is_some_and(|lon| sea.holds(lat, lon)))
		})
		.filter(|ship| {
			within == i64::MAX || ship.seen.is_some_and(|seen| seen >= now - within)
		})
		.collect();
	rank(&mut ships);
	Ok(Found::Ships {
		ships,
		attribution: Vec::new(),
		within: Some(if within == i64::MAX {
			"all".to_string()
		} else {
			spelled(within)
		}),
	})
}

/// What Digitraffic's own record of a vessel says: its name, its type, where it is for and how
/// deep it sits. `None` when it has no record.
async fn known_vessel(endpoints: &Endpoints, mmsi: &str) -> Option<Vessel> {
	let url = under(&endpoints.digitraffic, &format!("/vessels/{mmsi}")).ok()?;
	let answer = http::get(
		&url,
		"application/json",
		&[("digitraffic-user", DIGITRAFFIC_USER)],
	)
	.await
	.ok()?;
	if !answer.ok() {
		return None;
	}
	let found: Value = serde_json::from_slice(&answer.body).ok()?;
	let words = |key: &str| found[key].as_str().unwrap_or_default().trim().to_string();
	Some(Vessel {
		mmsi: mmsi.to_string(),
		name: words("name"),
		kind: ship_type(found["shipType"].as_i64()),
		destination: words("destination"),
		draught_m: found["draught"].as_f64().filter(|metres| *metres > 0.0),
		..Vessel::default()
	})
}

/// The position reports Digitraffic answered for one vessel, oldest first.
fn vessel_points<'a>(found: &'a Value, mmsi: &str) -> Vec<(&'a Value, Point)> {
	found["features"]
		.as_array()
		.into_iter()
		.flatten()
		.filter(|feature| {
			feature["mmsi"]
				.as_u64()
				.zip(mmsi.parse::<u64>().ok())
				.is_some_and(|(heard, asked)| heard == asked)
		})
		.filter_map(|feature| Some((feature, digitraffic_point(feature)?)))
		.collect()
}

/// One vessel's newest position of the day on Digitraffic, with what its own record says of it.
pub(super) async fn digitraffic_one(
	endpoints: &Endpoints,
	mmsi: &str,
	now: i64,
) -> Result<Found, ToolExecutionError> {
	let found = digitraffic(
		endpoints,
		"/locations",
		&[
			("mmsi", mmsi.to_string()),
			("from", ((now - DAY) * 1_000).to_string()),
		],
	)
	.await?;
	let known = known_vessel(endpoints, mmsi).await;
	let mut ships: Vec<Vessel> = vessel_points(&found, mmsi)
		.into_iter()
		.filter_map(|(feature, _)| digitraffic_vessel(feature, known.as_ref()))
		.collect();
	rank(&mut ships);
	Ok(Found::Ships {
		ships,
		attribution: Vec::new(),
		within: Some(spelled(DAY)),
	})
}

pub(super) async fn digitraffic_track(
	endpoints: &Endpoints,
	mmsi: &str,
	span: i64,
	now: i64,
) -> Result<Found, ToolExecutionError> {
	// A longer span would be more positions than one answer can hold.
	let asked = span.min(DAY);
	let found = digitraffic(
		endpoints,
		"/locations",
		&[
			("mmsi", mmsi.to_string()),
			("from", ((now - asked) * 1_000).to_string()),
			("to", (now * 1_000).to_string()),
		],
	)
	.await?;
	let known = known_vessel(endpoints, mmsi).await;
	let mut points: Vec<Point> = vessel_points(&found, mmsi)
		.into_iter()
		.map(|(_, point)| point)
		.collect();
	points.sort_by_key(|point| point.seen);
	Ok(Found::Track {
		name: known.map(|known| known.name).unwrap_or_default(),
		mmsi: mmsi.to_string(),
		points,
		attribution: Vec::new(),
		note: (asked < span).then(|| {
			"Digitraffic is asked for a day at most, whatever longer span was asked of it"
				.to_string()
		}),
	})
}
