//! `ship_track`: the vessels public receivers reported, Open Waters by default and
//! Digitraffic for the Baltic.

use std::{collections::HashMap, sync::Arc, time::Duration};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{DAY, Endpoints, ago, counted, measure, tight, unix_now};
use crate::loop_v1::tools::{dates, http, osint_lookup::under};

/// The most vessels one answer lists.
const MOST_VESSELS: usize = 100;

/// The most positions one track shows.
pub(super) const MOST_POINTS: usize = 12;

/// One kilometre, in degrees of latitude.
const KM_DEGREES: f64 = 111.32;

/// What Digitraffic is told this program is, as it asks every caller to say.
const DIGITRAFFIC_USER: &str = "refinery/1 (an open-source agent harness)";

/// How long Digitraffic's list of vessel names is held for, in this process.
const NAMES_FRESH: Duration = Duration::from_secs(3_600);

/// The largest box asked of a feed, in square degrees: Open Waters' limit for a caller with no
/// token.
const LARGEST_BOX: f64 = 100.0;

/// A vessel a feed last heard this long ago is still shown when no `max_age` is given.
const HEARD_WITHIN: i64 = 1_800;

/// A vessel moving at this many knots or more is under way. Open Waters calls one under a knot
/// stationary, and keeps it for seven days.
const UNDER_WAY: f64 = 1.0;

/// AIS marks a value it does not have with its largest number.
const NO_SPEED: f64 = 102.3;

const NO_COURSE: f64 = 360.0;

const SHIP_HEARD: &str = "what receivers heard, and not a complete picture: a vessel out of range \
                          of every receiver, or with its transponder off, is not in it, and a \
                          vessel last heard at its berth is shown where it stopped";

// ---------------------------------------------------------------------------------------
// ship_track
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ShipTrackArgs {
	/// A box as `minLat,minLon,maxLat,maxLon`, at most 100 square degrees.
	pub bbox: Option<String>,
	/// A vessel's MMSI, nine digits.
	pub mmsi: Option<String>,
	/// How old a position may be: `30m`, `6h` or `7d`, or `all`. Each feed's own rule when omitted.
	pub max_age: Option<String>,
	/// With an `mmsi`: its track over the `span` instead of its last position.
	pub track: Option<bool>,
	/// With `track`: how far back, as `6h` or `3d`. A day when omitted.
	pub span: Option<String>,
	/// `openwaters`, the default, or `digitraffic` for the Baltic.
	pub backend: Option<String>,
}

pub struct ShipTrack;

impl Tool for ShipTrack {
	const NAME: &'static str = "ship_track";
	type Error = ToolExecutionError;
	type Args = ShipTrackArgs;
	type Output = String;

	fn description(&self) -> String {
		"Vessels in a box, one by its MMSI, or one vessel's track, as public AIS receivers reported them: position, speed, course, navigational status, when it was heard, and the feed's attribution. Open Waters answers by default and Digitraffic for the Baltic. What receivers heard, which is not a complete picture."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"bbox":{"type":"string","description":"A box as minLat,minLon,maxLat,maxLon, at most 100 square degrees"},
			"mmsi":{"type":"string","description":"A vessel's MMSI, nine digits"},
			"max_age":{"type":"string","description":"How old a position may be, as 30m, 6h or 7d, or all; each feed's own rule when omitted"},
			"track":{"type":"boolean","description":"With an mmsi: its track over the span instead of its last position"},
			"span":{"type":"string","description":"With track: how far back, as 6h or 3d; a day when omitted"},
			"backend":{"type":"string","description":"openwaters, the default, or digitraffic for the Baltic"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		ship_track_in(&args, &Endpoints::live(), unix_now()).await
	}
}

/// A box on the sea, as it was asked and in numbers.
#[derive(Debug, Clone)]
pub(super) struct Sea {
	pub(super) south: f64,
	pub(super) west: f64,
	pub(super) north: f64,
	pub(super) east: f64,
	pub(super) asked: String,
}

impl Sea {
	fn degrees(&self) -> f64 {
		(self.north - self.south) * (self.east - self.west)
	}

	fn holds(&self, lat: f64, lon: f64) -> bool {
		self.south <= lat && lat <= self.north && self.west <= lon && lon <= self.east
	}

	/// The circle that holds the box, as Digitraffic asks for one: its middle in latitude and
	/// longitude, and its radius in kilometres.
	pub(super) fn circle(&self) -> (f64, f64, f64) {
		let mid_lat = (self.south + self.north) / 2.0;
		let mid_lon = (self.west + self.east) / 2.0;
		let half_lat = (self.north - self.south) / 2.0 * KM_DEGREES;
		let half_lon = (self.east - self.west) / 2.0 * KM_DEGREES * mid_lat.to_radians().cos();
		(mid_lat, mid_lon, half_lat.hypot(half_lon) * 1.02)
	}
}

/// What is asked of an AIS feed.
#[derive(Debug, Clone)]
enum Ask {
	Area(Sea),
	/// One vessel, and when a track is wanted, how many seconds of it.
	One {
		mmsi: String,
		track: Option<i64>,
	},
}

impl Ask {
	fn said(&self) -> String {
		match self {
			Self::Area(sea) => format!("box {}", sea.asked),
			Self::One {
				mmsi,
				track: Some(seconds),
			} => format!("track of MMSI {mmsi} over the last {}", spelled(*seconds)),
			Self::One {
				mmsi, track: None, ..
			} => format!("MMSI {mmsi}"),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeaFeed {
	OpenWaters,
	Digitraffic,
}

impl SeaFeed {
	fn name(self) -> &'static str {
		match self {
			Self::OpenWaters => "Open Waters AIS",
			Self::Digitraffic => "Digitraffic, Fintraffic's feed for the Baltic",
		}
	}

	/// What the feed asks of whoever uses it.
	fn terms(self) -> &'static str {
		match self {
			Self::OpenWaters => {
				"Open Waters AIS (https://openwaters.io/ais/), which asks for the attribution \
				 above to travel with its data"
			}
			Self::Digitraffic => {
				"Digitraffic by Fintraffic (https://www.digitraffic.fi/en/marine-traffic/), \
				 its data under CC BY 4.0"
			}
		}
	}
}

/// A span as the feeds take it: whole seconds, or a number with `s`, `m`, `h` or `d`.
pub(super) fn seconds(text: &str) -> Option<i64> {
	let text = text.trim();
	let end = text
		.find(|letter: char| letter.is_ascii_alphabetic())
		.unwrap_or(text.len());
	let count: i64 = text[..end].parse().ok()?;
	let each = match &text[end..] {
		"" | "s" => 1,
		"m" => 60,
		"h" => 3_600,
		"d" => DAY,
		_ => return None,
	};
	count.checked_mul(each)
}

/// A number of seconds as a person writes it.
pub(super) fn spelled(seconds: i64) -> String {
	match seconds {
		s if s % DAY == 0 => format!("{} d", s / DAY),
		s if s % 3_600 == 0 => format!("{} h", s / 3_600),
		s if s % 60 == 0 => format!("{} min", s / 60),
		s => format!("{s} s"),
	}
}

/// What was asked, and the oldest position wanted: `None` for each feed's own rule, and
/// [`i64::MAX`] for `all`.
fn ask(args: &ShipTrackArgs) -> Result<(Ask, Option<i64>), ToolExecutionError> {
	let say = |what: &str| ToolExecutionError::other(what.to_string());
	let area = args
		.bbox
		.as_deref()
		.is_some_and(|text| !text.trim().is_empty());
	let one = args
		.mmsi
		.as_deref()
		.is_some_and(|text| !text.trim().is_empty());
	match (area, one) {
		(true, true) => return Err(say("ask for a box (bbox) or an mmsi, not both")),
		(false, false) => {
			return Err(say(
				"give a box (bbox, as minLat,minLon,maxLat,maxLon) or an mmsi",
			));
		}
		_ => {}
	}
	let max_age =
		match args.max_age.as_deref().map(str::trim) {
			Some("") | None => None,
			Some("all") => Some(i64::MAX),
			Some(text) => Some(seconds(text).filter(|seconds| *seconds > 0).ok_or_else(
				|| {
					ToolExecutionError::other(format!(
						"max_age is a number with s, m, h or d after it, as 30m or 6h, or all, not \
				 {text:?}"
					))
				},
			)?),
		};
	if args.track.unwrap_or(false) && !one {
		return Err(say("track needs an mmsi"));
	}
	if area {
		let asked = args.bbox.as_deref().unwrap_or_default().replace(' ', "");
		let bounds: Vec<f64> = asked
			.split(',')
			.map(|bound| bound.parse().ok())
			.collect::<Option<Vec<f64>>>()
			.ok_or_else(|| say("bbox is four numbers, minLat,minLon,maxLat,maxLon"))?;
		let [south, west, north, east] = bounds[..] else {
			return Err(say("bbox is four numbers, minLat,minLon,maxLat,maxLon"));
		};
		if !(-90.0..=90.0).contains(&south)
			|| !(-90.0..=90.0).contains(&north)
			|| !(-180.0..=180.0).contains(&west)
			|| !(-180.0..=180.0).contains(&east)
			|| south >= north
			|| west >= east
		{
			return Err(say(
				"bbox is minLat,minLon,maxLat,maxLon, each latitude in -90..=90 and each \
				 longitude in -180..=180, with the low bounds first",
			));
		}
		let sea = Sea {
			south,
			west,
			north,
			east,
			asked,
		};
		if sea.degrees() > LARGEST_BOX {
			return Err(ToolExecutionError::other(format!(
				"a box is at most {LARGEST_BOX} square degrees, and this one is {}",
				sea.degrees()
			)));
		}
		return Ok((Ask::Area(sea), max_age));
	}
	let mmsi = args.mmsi.as_deref().unwrap_or_default().trim();
	if mmsi.len() != 9 || !mmsi.bytes().all(|byte| byte.is_ascii_digit()) {
		return Err(ToolExecutionError::other(format!(
			"mmsi is nine digits, as 367792310, not {mmsi:?}"
		)));
	}
	let track = if args.track.unwrap_or(false) {
		let span = match args.span.as_deref().map(str::trim) {
			Some("") | None => DAY,
			Some(text) => seconds(text)
				.filter(|seconds| (60..=366 * DAY).contains(seconds))
				.ok_or_else(|| {
					ToolExecutionError::other(format!(
						"span is a number of minutes, hours or days from one minute to 366 days, \
						 as 6h or 3d, not {text:?}"
					))
				})?,
		};
		Some(span)
	} else {
		if args
			.span
			.as_deref()
			.is_some_and(|text| !text.trim().is_empty())
		{
			return Err(say("span needs track: true"));
		}
		None
	};
	Ok((
		Ask::One {
			mmsi: mmsi.to_string(),
			track,
		},
		max_age,
	))
}

fn sea_feed(args: &ShipTrackArgs) -> Result<SeaFeed, ToolExecutionError> {
	let named = args
		.backend
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.to_ascii_lowercase();
	match named.as_str() {
		"" | "auto" | "openwaters" | "open_waters" => Ok(SeaFeed::OpenWaters),
		"digitraffic" => Ok(SeaFeed::Digitraffic),
		other => Err(ToolExecutionError::other(format!(
			"backend is openwaters or digitraffic, not {other:?}"
		))),
	}
}

/// One vessel as both feeds report it.
#[derive(Debug, Clone, Default)]
struct Vessel {
	mmsi: String,
	name: String,
	kind: String,
	speed_kt: Option<f64>,
	course: Option<f64>,
	heading: Option<f64>,
	status: String,
	lat: Option<f64>,
	lon: Option<f64>,
	/// When it was heard, in Unix seconds.
	seen: Option<i64>,
	destination: String,
	draught_m: Option<f64>,
	flag: String,
	length_m: Option<f64>,
}

/// One position of a track.
#[derive(Debug, Clone, Copy)]
pub(super) struct Point {
	pub(super) lat: f64,
	pub(super) lon: f64,
	pub(super) seen: i64,
	pub(super) speed_kt: Option<f64>,
	pub(super) course: Option<f64>,
}

/// What a feed answered, in the two shapes there are.
enum Found {
	Ships {
		ships: Vec<Vessel>,
		attribution: Vec<String>,
		/// How the ages of the positions were cut, when they were cut here.
		within: Option<String>,
	},
	Track {
		name: String,
		points: Vec<Point>,
		attribution: Vec<String>,
		note: Option<String>,
	},
}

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

/// Under way first, and then the most recently heard.
fn rank(ships: &mut [Vessel]) {
	ships.sort_by(|a, b| {
		let moving = |ship: &Vessel| ship.speed_kt.is_some_and(|kn| kn >= UNDER_WAY);
		match (moving(a), moving(b)) {
			(true, false) => std::cmp::Ordering::Less,
			(false, true) => std::cmp::Ordering::Greater,
			_ => b.seen.cmp(&a.seen),
		}
	});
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

async fn openwaters_area(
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

async fn openwaters_one(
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

async fn openwaters_track(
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
		points,
		attribution: attribution(&found["attribution"]),
		note: Some(format!(
			"the feed kept the positions that hold the path, at least {} m off the line through \
			 those it kept{cut}",
			found["properties"]["tolerance_m"].as_i64().unwrap_or(0)
		)),
	})
}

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

async fn digitraffic_area(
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
async fn digitraffic_one(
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

async fn digitraffic_track(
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
		points,
		attribution: Vec::new(),
		note: (asked < span).then(|| {
			"Digitraffic is asked for a day at most, whatever longer span was asked of it"
				.to_string()
		}),
	})
}

fn push(parts: &mut Vec<String>, words: String) {
	if !words.is_empty() {
		parts.push(words);
	}
}

fn vessel_line(ship: &Vessel, now: i64) -> String {
	let mut parts = vec![
		if ship.name.is_empty() {
			"(no name)".to_string()
		} else {
			ship.name.clone()
		},
		format!("MMSI {}", ship.mmsi),
	];
	push(&mut parts, ship.kind.clone());
	if !ship.flag.is_empty() {
		parts.push(format!("flag {}", ship.flag));
	}
	if let Some(metres) = ship.length_m {
		parts.push(format!("{} m long", metres.round()));
	}
	if let Some(knots) = ship.speed_kt {
		parts.push(format!("{knots:.1} kt"));
	}
	if let Some(course) = ship.course {
		parts.push(format!("course {course:.0}°"));
	}
	if let Some(heading) = ship.heading {
		parts.push(format!("heading {heading:.0}°"));
	}
	push(&mut parts, ship.status.clone());
	if !ship.destination.is_empty() {
		parts.push(format!("for {}", ship.destination));
	}
	if let Some(metres) = ship.draught_m {
		parts.push(format!("draught {metres:.1} m"));
	}
	parts.push(match (ship.lat, ship.lon) {
		(Some(lat), Some(lon)) => format!("{lat:.4}, {lon:.4}"),
		_ => "no position reported".to_string(),
	});
	if let Some(seen) = ship.seen {
		parts.push(format!(
			"heard {}{}",
			dates::stamp(seen),
			ago(now - seen)
				.map(|words| format!(" ({words})"))
				.unwrap_or_default()
		));
	}
	parts.join(" · ")
}

fn ships_text(ships: &[Vessel], now: i64, area: bool, within: Option<&str>) -> String {
	if ships.is_empty() {
		return if area {
			"no vessel heard in the box just now\n".to_string()
		} else {
			"no vessel answered: the feed has not heard that MMSI\n".to_string()
		};
	}
	let mut out = String::new();
	if area {
		let moving = ships
			.iter()
			.filter(|ship| ship.speed_kt.is_some_and(|kn| kn >= UNDER_WAY))
			.count();
		out.push_str(&format!(
			"{} heard in the box{}, {} of them under way; under way first, then newest \
			 first{}\n",
			counted(ships.len(), "vessel", "vessels"),
			match within {
				Some("all") => ", however long ago".to_string(),
				Some(span) => format!(" in the last {span}"),
				None => String::new(),
			},
			moving,
			if ships.len() > MOST_VESSELS {
				format!(", the first {MOST_VESSELS} shown")
			} else {
				String::new()
			}
		));
	}
	for (index, ship) in ships.iter().take(MOST_VESSELS).enumerate() {
		out.push_str(&format!("{}. {}\n", index + 1, vessel_line(ship, now)));
	}
	out
}

fn track_text(name: &str, mmsi: &str, points: &[Point], note: Option<&str>) -> String {
	if points.is_empty() {
		return "no positions heard in that time\n".to_string();
	}
	let (first, last) = (&points[0], &points[points.len() - 1]);
	let covered: f64 = points
		.windows(2)
		.map(|pair| measure(pair[0].lat, pair[0].lon, pair[1].lat, pair[1].lon).0)
		.sum();
	let speeds: Vec<f64> = points.iter().filter_map(|point| point.speed_kt).collect();
	let mut parts = vec![
		if name.is_empty() {
			format!("MMSI {mmsi}")
		} else {
			format!("{name} · MMSI {mmsi}")
		},
		format!(
			"{} from {} to {}",
			counted(points.len(), "position", "positions"),
			dates::stamp(first.seen),
			dates::stamp(last.seen)
		),
		format!(
			"from {:.4}, {:.4} to {:.4}, {:.4}",
			first.lat, first.lon, last.lat, last.lon
		),
		format!("about {} NM covered", tight(covered)),
	];
	if let (Some(low), Some(high)) = (
		speeds.iter().cloned().reduce(f64::min),
		speeds.iter().cloned().reduce(f64::max),
	) {
		parts.push(format!("{} to {} knots", tight(low), tight(high)));
	}
	let mut out = format!("{}\n", parts.join(" · "));
	for point in sample(points, MOST_POINTS) {
		out.push_str(&format!(
			"· {} · {:.4}, {:.4}",
			dates::stamp(point.seen),
			point.lat,
			point.lon
		));
		if let Some(knots) = point.speed_kt {
			out.push_str(&format!(" · {knots:.1} kt"));
		}
		if let Some(course) = point.course {
			out.push_str(&format!(" · course {course:.0}°"));
		}
		out.push('\n');
	}
	if let Some(note) = note {
		out.push_str(note);
		out.push('\n');
	}
	out
}

/// Every `step`-th position from the first to the last.
pub(super) fn sample(points: &[Point], most: usize) -> Vec<Point> {
	if points.len() <= most {
		return points.to_vec();
	}
	let step = (points.len() - 1) as f64 / (most - 1) as f64;
	(0..most)
		.map(|index| points[(index as f64 * step).round() as usize])
		.collect()
}

pub(crate) async fn ship_track_in(
	args: &ShipTrackArgs,
	endpoints: &Endpoints,
	now: i64,
) -> Result<String, ToolExecutionError> {
	let (ask, max_age) = ask(args)?;
	let feed = sea_feed(args)?;
	let found = match (feed, &ask) {
		(SeaFeed::OpenWaters, Ask::Area(sea)) => {
			openwaters_area(endpoints, sea, max_age_text(args)).await?
		}
		(SeaFeed::OpenWaters, Ask::One { mmsi, track: None }) => {
			openwaters_one(endpoints, mmsi).await?
		}
		(
			SeaFeed::OpenWaters,
			Ask::One {
				mmsi,
				track: Some(span),
			},
		) => openwaters_track(endpoints, mmsi, *span, now).await?,
		(SeaFeed::Digitraffic, Ask::Area(sea)) => {
			digitraffic_area(endpoints, sea, max_age, now).await?
		}
		(SeaFeed::Digitraffic, Ask::One { mmsi, track: None }) => {
			digitraffic_one(endpoints, mmsi, now).await?
		}
		(
			SeaFeed::Digitraffic,
			Ask::One {
				mmsi,
				track: Some(span),
			},
		) => digitraffic_track(endpoints, mmsi, *span, now).await?,
	};
	let area = matches!(ask, Ask::Area(_));
	let mut out = format!(
		"ship_track: {} · {} · asked {}\n",
		ask.said(),
		feed.name(),
		dates::stamp(now)
	);
	match &found {
		Found::Ships {
			ships,
			attribution,
			within,
		} => {
			out.push_str(&ships_text(ships, now, area, within.as_deref()));
			credit(&mut out, attribution);
		}
		Found::Track {
			name,
			points,
			attribution,
			note,
		} => {
			let Ask::One { mmsi, .. } = &ask else {
				unreachable!("a track is asked of one vessel")
			};
			out.push_str(&track_text(name, mmsi, points, note.as_deref()));
			credit(&mut out, attribution);
		}
	}
	out.push_str(SHIP_HEARD);
	out.push('\n');
	out.push_str(feed.terms());
	Ok(out)
}

fn credit(out: &mut String, attribution: &[String]) {
	if !attribution.is_empty() {
		out.push_str(&format!("attribution: {}\n", attribution.join("; ")));
	}
}

fn max_age_text(args: &ShipTrackArgs) -> Option<&str> {
	args.max_age
		.as_deref()
		.map(str::trim)
		.filter(|text| !text.is_empty())
}

/// An AIS navigational status in words. The numbers 9 to 15 are not defined, and say nothing.
pub(super) fn nav_status(code: Option<i64>) -> &'static str {
	match code {
		Some(0) => "under way using engine",
		Some(1) => "at anchor",
		Some(2) => "not under command",
		Some(3) => "restricted manoeuvrability",
		Some(4) => "constrained by draught",
		Some(5) => "moored",
		Some(6) => "aground",
		Some(7) => "engaged in fishing",
		Some(8) => "under way sailing",
		_ => "",
	}
}

/// An AIS ship type in words, as the number's tens place says it and its units place refines it.
pub(super) fn ship_type(code: Option<i64>) -> String {
	let Some(code) = code.filter(|code| *code != 0) else {
		return String::new();
	};
	let words = match code {
		20..=29 => "wing in ground",
		30 => "fishing",
		31 => "towing",
		32 => "towing, large",
		33 => "dredging",
		34 => "diving operations",
		35 => "military operations",
		36 => "sailing",
		37 => "pleasure craft",
		40..=49 => "high-speed craft",
		50 => "pilot vessel",
		51 => "search and rescue",
		52 => "tug",
		53 => "port tender",
		54 => "anti-pollution",
		55 => "law enforcement",
		58 => "medical transport",
		60..=69 => "passenger",
		70..=79 => "tanker",
		80..=89 => "cargo",
		_ => "another type of vessel",
	};
	format!("{words} (type {code})")
}

#[cfg(test)]
mod tests {
	use super::super::tests::{NOW, STAMP, asked, at};
	use super::*;
	use crate::loop_v1::tools::http::standin;
	use std::time::Instant;

	const SHIPS: &str = r#"{"type":"FeatureCollection","features":[
{"type":"Feature","id":367000001,"geometry":{"type":"Point","coordinates":[-95.07924,29.76755166666667]},"properties":{"callsign":"WDJ0001","cog":207.5,"destination":"US^077N>0N7K","draught":3,"flag":"US","heading":215,"kind":"vessel","length":117,"mmsi":367000001,"name":"TEST TUG","nav_status":12,"seen":"2026-12-06T01:59:46Z","sog":6.2,"type":52}},
{"type":"Feature","id":367000002,"geometry":{"type":"Point","coordinates":[-95.13401166666667,29.73063]},"properties":{"callsign":"V7B0002","cog":152.8,"flag":"MH","heading":53,"kind":"vessel","length":183,"mmsi":367000002,"name":"TEST TANKER","nav_status":5,"seen":"2026-12-06T01:58:00Z","sog":0,"type":89}},
{"type":"Feature","id":990000003,"geometry":{"type":"Point","coordinates":[-95.2,29.8]},"properties":{"kind":"aton","mmsi":990000003,"name":"TEST BUOY","seen":"2025-12-01T00:00:00Z"}}
],"attribution":{"aisstream":"Open Waters AIS (https://openwaters.io/ais/). aisstream.io","aishub":"Open Waters AIS (https://openwaters.io/ais/). AISHub (https://www.aishub.net)"}}"#;

	const TRACK: &str = r#"{"type":"Feature","id":367000001,"geometry":{"type":"LineString","coordinates":[[-95.05,29.70],[-95.10,29.80],[-95.15,29.90]]},"properties":{"breaks":[],"cog":[323.8,200.0,202.7],"from":"2026-12-05T20:10:00Z","heading":[332,210,209],"interval":0,"mmsi":367000001,"name":"TEST TUG","nav_status":[12,12,12],"points":3,"simplified":true,"sog":[7.8,7.0,5.9],"times":["2026-12-05T20:10:04Z","2026-12-06T00:00:00Z","2026-12-06T02:09:47Z"],"to":"2026-12-06T02:13:07Z","tolerance_m":15,"truncated":false},"attribution":{"aishub":"Open Waters AIS (https://openwaters.io/ais/)"}}"#;

	fn box_args(backend: Option<&str>, max_age: Option<&str>) -> ShipTrackArgs {
		ShipTrackArgs {
			bbox: Some("29.65,-95.15,29.95,-94.75".to_string()),
			mmsi: None,
			max_age: max_age.map(str::to_string),
			track: None,
			span: None,
			backend: backend.map(str::to_string),
		}
	}

	#[tokio::test]
	async fn vessels_in_a_box_are_read_from_open_waters_with_its_attribution() {
		let (base, seen) = standin::serve(vec![
			standin::route("/vessels", 200, "application/json", SHIPS),
			standin::route("/vessels/367000001/track", 200, "application/json", TRACK),
		]);
		let endpoints = at(&base);
		let out = ship_track_in(&box_args(None, Some("6h")), &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"ship_track: box 29.65,-95.15,29.95,-94.75 · Open Waters AIS · asked {STAMP}"
			)
		);
		// The one under way comes first, whatever the feed's order.
		assert_eq!(
			lines[1],
			"3 vessels heard in the box, 1 of them under way; under way first, then newest first"
		);
		assert_eq!(
			lines[2],
			"1. TEST TUG · MMSI 367000001 · tug (type 52) · flag US · 117 m long · 6.2 kt · course \
			 208° · heading 215° · for US^077N>0N7K · draught 3.0 m · 29.7676, -95.0792 · heard \
			 2026-12-06T01:59:46Z (3 min ago)"
		);
		assert_eq!(
			lines[3],
			"2. TEST TANKER · MMSI 367000002 · cargo (type 89) · flag MH · 183 m long · 0.0 kt · \
			 course 153° · heading 53° · moored · 29.7306, -95.1340 · heard 2026-12-06T01:58:00Z \
			 (5 min ago)"
		);
		assert_eq!(
			lines[4],
			"3. TEST BUOY · MMSI 990000003 · aid to navigation · 29.8000, -95.2000 · heard \
			 2025-12-01T00:00:00Z (370 d ago)"
		);
		assert_eq!(
			lines[5],
			"attribution: Open Waters AIS (https://openwaters.io/ais/). AISHub \
			 (https://www.aishub.net); Open Waters AIS (https://openwaters.io/ais/). aisstream.io"
		);
		assert!(lines[6].starts_with("what receivers heard"), "{out}");
		assert!(
			lines[7].starts_with("Open Waters AIS (https://openwaters.io/ais/), which asks"),
			"{out}"
		);
		assert_eq!(lines.len(), 8, "{out}");
		let requests = asked(&seen);
		assert!(
			requests[0].starts_with(
				"GET /vessels?bbox=29.65%2C-95.15%2C29.95%2C-94.75&max_age=6h HTTP/1.1 | "
			),
			"{requests:?}"
		);
	}

	#[tokio::test]
	async fn a_vessel_is_found_by_its_mmsi_and_its_track_over_a_span() {
		let (base, seen) = standin::serve(vec![
			standin::route("/vessels", 200, "application/json", SHIPS),
			standin::route("/vessels/367000001/track", 200, "application/json", TRACK),
		]);
		let endpoints = at(&base);
		let one = ShipTrackArgs {
			mmsi: Some("367000001".to_string()),
			..Default::default()
		};
		let out = ship_track_in(&one, &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!("ship_track: MMSI 367000001 · Open Waters AIS · asked {STAMP}")
		);
		assert_eq!(
			lines[1],
			"1. TEST TUG · MMSI 367000001 · tug (type 52) · flag US · 117 m long · 6.2 kt · course 208° · heading 215° · for US^077N>0N7K · draught 3.0 m · 29.7676, -95.0792 · heard 2026-12-06T01:59:46Z (3 min ago)"
		);
		assert!(
			lines[2].starts_with("attribution: Open Waters AIS"),
			"{out}"
		);

		let tracked = ShipTrackArgs {
			mmsi: Some("367000001".to_string()),
			track: Some(true),
			span: Some("6h".to_string()),
			..Default::default()
		};
		let out = ship_track_in(&tracked, &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"ship_track: track of MMSI 367000001 over the last 6 h · Open Waters AIS · asked \
				 {STAMP}"
			)
		);
		assert_eq!(
			lines[1],
			"TEST TUG · MMSI 367000001 · 3 positions from 2026-12-05T20:10:04Z to \
			 2026-12-06T02:09:47Z · from 29.7000, -95.0500 to 29.9000, -95.1500 · about 13.1 NM \
			 covered · 5.9 to 7.8 knots"
		);
		assert_eq!(
			lines[2],
			"· 2026-12-05T20:10:04Z · 29.7000, -95.0500 · 7.8 kt · course 324°"
		);
		assert_eq!(
			lines[5],
			"the feed kept the positions that hold the path, at least 15 m off the line through \
			 those it kept"
		);
		let requests = asked(&seen);
		assert!(
			requests[1].starts_with(
				"GET /vessels/367000001/track?from=2026-12-05T20%3A03%3A00Z&limit=1000 HTTP/1.1 | "
			),
			"{requests:?}"
		);
	}

	const DT_LOCATIONS: &str = r#"{"type":"FeatureCollection","dataUpdatedTime":"2026-12-06T02:02:38Z","features":[
{"mmsi":276000001,"type":"Feature","geometry":{"type":"Point","coordinates":[24.9,60.0]},"properties":{"mmsi":276000001,"sog":9.5,"cog":123.4,"navStat":0,"heading":124,"timestamp":5,"timestampExternal":1796522558000}},
{"mmsi":276000002,"type":"Feature","geometry":{"type":"Point","coordinates":[25.1,60.1]},"properties":{"mmsi":276000002,"sog":0.0,"cog":360.0,"navStat":5,"heading":511,"timestamp":50,"timestampExternal":1796522490000}},
{"mmsi":276000003,"type":"Feature","geometry":{"type":"Point","coordinates":[18.038917,59.322338]},"properties":{"mmsi":276000003,"sog":0.0,"cog":41.9,"navStat":5,"timestamp":5,"timestampExternal":1796522558000}},
{"mmsi":276000004,"type":"Feature","geometry":{"type":"Point","coordinates":[25.0,60.0]},"properties":{"mmsi":276000004,"sog":0.0,"cog":360.0,"navStat":5,"timestamp":5,"timestampExternal":1796493780000}}
]}"#;

	const DT_NAMES: &str = r#"[{"callSign":"ES0001","destination":"EE HUN","draught":15,"imo":0,"mmsi":276000001,"name":"TEST SHIP ONE","shipType":70},{"callSign":"FI0002","destination":"","draught":0,"mmsi":276000002,"name":"TEST SHIP TWO","shipType":37}]"#;

	fn baltic(backend: Option<&str>, max_age: Option<&str>) -> ShipTrackArgs {
		ShipTrackArgs {
			bbox: Some("59.9,24.8,60.2,25.2".to_string()),
			mmsi: None,
			max_age: max_age.map(str::to_string),
			track: None,
			span: None,
			backend: backend.map(str::to_string),
		}
	}

	#[tokio::test]
	async fn digitraffic_is_asked_for_a_circle_and_the_answer_is_cut_to_the_box() {
		let (base, seen) = standin::serve(vec![
			standin::route("/locations", 200, "application/json", DT_LOCATIONS),
			standin::route("/vessels", 200, "application/json", DT_NAMES),
		]);
		let endpoints = at(&base);
		let out = ship_track_in(&baltic(Some("digitraffic"), None), &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"ship_track: box 59.9,24.8,60.2,25.2 · Digitraffic, Fintraffic's feed for the \
				 Baltic · asked {STAMP}"
			)
		);
		// The third report lies outside the box and the fourth is eight hours old.
		assert_eq!(
			lines[1],
			"2 vessels heard in the box in the last 30 min, 1 of them under way; under way first, \
			 then newest first"
		);
		assert_eq!(
			lines[2],
			"1. TEST SHIP ONE · MMSI 276000001 · tanker (type 70) · 9.5 kt · course 123° · heading \
			 124° · under way using engine · for EE HUN · draught 15.0 m · 60.0000, 24.9000 · heard \
			 2026-12-06T02:02:38Z (22 s ago)"
		);
		assert_eq!(
			lines[3],
			"2. TEST SHIP TWO · MMSI 276000002 · pleasure craft (type 37) · 0.0 kt · moored · \
			 60.1000, 25.1000 · heard 2026-12-06T02:01:30Z (1 min ago)"
		);
		assert!(lines[4].starts_with("what receivers heard"), "{out}");
		assert!(
			lines[5].starts_with(
				"Digitraffic by Fintraffic (https://www.digitraffic.fi/en/marine-traffic/)"
			),
			"{out}"
		);
		assert_eq!(lines.len(), 6, "{out}");
		let requests = asked(&seen);
		assert!(
			requests[0].starts_with(
				"GET /locations?latitude=60.0500&longitude=25.0000&radius=20.5 HTTP/1.1 | "
			) && requests[0]
				.contains("digitraffic-user: refinery/1 (an open-source agent harness)"),
			"{requests:?}"
		);
		assert!(
			requests[1].starts_with("GET /vessels HTTP/1.1 | "),
			"{requests:?}"
		);

		// A longer age keeps the old report, and `all` keeps every one in the box.
		let out = ship_track_in(&baltic(Some("digitraffic"), Some("12h")), &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains("3 vessels heard in the box in the last 12 h, 1 of them under way")
				&& out.contains(
					"3. (no name) · MMSI 276000004 · 0.0 kt · moored · 60.0000, 25.0000 · heard \
					 2026-12-05T18:03:00Z (8 h ago)",
				),
			"{out}"
		);
	}

	#[tokio::test]
	async fn a_vessel_and_its_track_on_digitraffic() {
		let (base, seen) = standin::serve(vec![
			standin::route("/locations", 200, "application/json", DT_LOCATIONS),
			standin::route(
				"/vessels/276000001",
				200,
				"application/json",
				r#"{"callSign":"ES0001","destination":"EE HUN","draught":15,"imo":0,"mmsi":276000001,"name":"TEST SHIP ONE","shipType":70}"#,
			),
		]);
		let endpoints = at(&base);
		let one = ShipTrackArgs {
			mmsi: Some("276000001".to_string()),
			backend: Some("digitraffic".to_string()),
			..Default::default()
		};
		let out = ship_track_in(&one, &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"ship_track: MMSI 276000001 · Digitraffic, Fintraffic's feed for the Baltic · \
				 asked {STAMP}"
			)
		);
		// Its own record names it; the other vessels in the feed's answer are not shown.
		assert_eq!(
			lines[1],
			"1. TEST SHIP ONE · MMSI 276000001 · tanker (type 70) · 9.5 kt · course 123° · heading \
			 124° · under way using engine · for EE HUN · draught 15.0 m · 60.0000, 24.9000 · heard \
			 2026-12-06T02:02:38Z (22 s ago)"
		);
		assert!(lines[2].starts_with("what receivers heard"), "{out}");

		// A track of three days is a day on Digitraffic, and the answer says so.
		let tracked = ShipTrackArgs {
			mmsi: Some("276000001".to_string()),
			backend: Some("digitraffic".to_string()),
			track: Some(true),
			span: Some("3d".to_string()),
			..Default::default()
		};
		let out = ship_track_in(&tracked, &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"ship_track: track of MMSI 276000001 over the last 3 d · Digitraffic, Fintraffic's \
				 feed for the Baltic · asked {STAMP}"
			)
		);
		assert!(
			lines[1].starts_with("TEST SHIP ONE · MMSI 276000001 · 1 position from "),
			"{out}"
		);
		assert_eq!(
			lines[3],
			"Digitraffic is asked for a day at most, whatever longer span was asked of it"
		);
		let requests = asked(&seen);
		assert!(
			requests[0]
				.starts_with("GET /locations?mmsi=276000001&from=1796436180000 HTTP/1.1 | ")
				&& requests[2].starts_with(
					"GET /locations?mmsi=276000001&from=1796436180000&to=1796522580000 HTTP/1.1 | "
				),
			"{requests:?}"
		);
	}

	#[tokio::test]
	async fn what_a_ship_feed_cannot_be_asked_is_said_before_anything_is_sent() {
		let errors = [
			(ShipTrackArgs::default(), "give a box (bbox"),
			(
				ShipTrackArgs {
					bbox: Some("29.65,-95.15,29.95,-94.75".to_string()),
					track: Some(true),
					..Default::default()
				},
				"track needs an mmsi",
			),
			(
				ShipTrackArgs {
					bbox: Some("29.65,-95.15,29.95,-94.75".to_string()),
					mmsi: Some("367792310".to_string()),
					..Default::default()
				},
				"ask for a box (bbox) or an mmsi, not both",
			),
			(
				ShipTrackArgs {
					bbox: Some("29.65,-95.15".to_string()),
					..Default::default()
				},
				"bbox is four numbers",
			),
			(
				ShipTrackArgs {
					bbox: Some("29.95,-94.75,29.65,-95.15".to_string()),
					..Default::default()
				},
				"with the low bounds first",
			),
			(
				ShipTrackArgs {
					bbox: Some("0,0,20,20".to_string()),
					..Default::default()
				},
				"a box is at most 100 square degrees, and this one is 400",
			),
			(
				baltic(None, Some("soon")),
				"max_age is a number with s, m, h or d after it",
			),
			(
				ShipTrackArgs {
					mmsi: Some("36779231".to_string()),
					..Default::default()
				},
				"mmsi is nine digits",
			),
			(
				ShipTrackArgs {
					mmsi: Some("367792310".to_string()),
					track: Some(true),
					span: Some("2w".to_string()),
					..Default::default()
				},
				"span is a number of minutes, hours or days",
			),
			(
				ShipTrackArgs {
					mmsi: Some("367792310".to_string()),
					span: Some("6h".to_string()),
					..Default::default()
				},
				"span needs track: true",
			),
			(
				box_args(Some("marinetraffic"), None),
				"backend is openwaters or digitraffic, not \"marinetraffic\"",
			),
		];
		let endpoints = at("http://127.0.0.1:9");
		for (args, said) in errors {
			let refused = ship_track_in(&args, &endpoints, NOW)
				.await
				.expect_err("refused")
				.to_string();
			assert!(refused.contains(said), "{said:?} against {refused}");
		}
	}

	/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_ship_track`
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_ship_track() {
		let endpoints = Endpoints::live();
		// The Houston Ship Channel, and a stretch of the Baltic off Helsinki.
		let started = Instant::now();
		let ships = ship_track_in(&box_args(None, None), &endpoints, unix_now())
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- Open Waters, {:?}\n{ships}", started.elapsed());
		let started = Instant::now();
		let ships = ship_track_in(&baltic(Some("digitraffic"), None), &endpoints, unix_now())
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- Digitraffic, {:?}\n{ships}", started.elapsed());
	}
}
