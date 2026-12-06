//! `flight_track` and `ship_track`: what public receivers reported, from the feeds that publish
//! it.
//!
//! Each answer says which feed answered and when. Each is what receivers heard and not a
//! complete picture: an aircraft or a vessel out of range of every receiver, or transmitting
//! nothing, is not in it, and a feed shows a vessel last heard at its berth where it stopped.
//! adsb.fi allows a request a second and asks for personal, non-commercial use; OpenSky lets a
//! caller with no account at the latest positions only and a daily allowance, and the answer says
//! what is left of it; each AIS feed has its own terms, so the answer carries the feed's
//! attribution.

use std::{
	collections::HashMap,
	sync::Arc,
	time::{Duration, Instant},
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{dates, http, osint_lookup::under};

/// The most aircraft one answer lists.
const MOST_AIRCRAFT: usize = 100;
/// The most vessels one answer lists.
const MOST_VESSELS: usize = 100;
/// The most positions one track shows.
const MOST_POINTS: usize = 12;
/// One nautical mile, in degrees of latitude.
const NM_DEGREES: f64 = 1.0 / 60.0;
/// One kilometre, in degrees of latitude.
const KM_DEGREES: f64 = 111.32;
/// adsb.fi answers the public once a second.
const ADSB_PAUSE: Duration = Duration::from_secs(1);
/// What Digitraffic is told this program is, as it asks every caller to say.
const DIGITRAFFIC_USER: &str = "refinery/1 (an open-source agent harness)";
/// How long Digitraffic's list of vessel names is held for, in this process.
const NAMES_FRESH: Duration = Duration::from_secs(3_600);
/// The largest box asked of a feed, in square degrees: Open Waters' limit for a caller with no
/// token.
const LARGEST_BOX: f64 = 100.0;
/// A vessel a feed last heard this long ago is still shown when no `max_age` is given.
const HEARD_WITHIN: i64 = 1_800;
/// A day, in seconds.
const DAY: i64 = 86_400;
/// A vessel moving at this many knots or more is under way. Open Waters calls one under a knot
/// stationary, and keeps it for seven days.
const UNDER_WAY: f64 = 1.0;
/// AIS marks a value it does not have with its largest number.
const NO_SPEED: f64 = 102.3;
const NO_COURSE: f64 = 360.0;

const FLIGHT_HEARD: &str = "what receivers heard when they were asked, and not a complete \
                            picture: an aircraft out of range of the feed's receivers, or \
                            transmitting no position, is not in it";
const SHIP_HEARD: &str = "what receivers heard, and not a complete picture: a vessel out of range \
                          of every receiver, or with its transponder off, is not in it, and a \
                          vessel last heard at its berth is shown where it stopped";

// ---------------------------------------------------------------------------------------
// flight_track
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FlightTrackArgs {
	/// A point's latitude in decimal degrees, with `lon`.
	pub lat: Option<f64>,
	/// A point's longitude in decimal degrees, with `lat`.
	pub lon: Option<f64>,
	/// A radius around the point in nautical miles, 1 to 250. Fifty when omitted.
	pub radius_nm: Option<f64>,
	/// An aircraft's callsign, as `DAL682`: asks that one aircraft. OpenSky cannot search by one.
	pub callsign: Option<String>,
	/// An aircraft's transponder address, as `a9336d`: asks that one aircraft.
	pub icao24: Option<String>,
	/// `adsbfi`, the default, or `opensky`.
	pub backend: Option<String>,
}

pub struct FlightTrack;

impl Tool for FlightTrack {
	const NAME: &'static str = "flight_track";
	type Error = ToolExecutionError;
	type Args = FlightTrackArgs;
	type Output = String;

	fn description(&self) -> String {
		"Aircraft around a point, or one by its callsign or its transponder address, as public receivers reported them: position, altitude, speed, course and how old the report is. adsb.fi answers by default and OpenSky second. What receivers heard, which is not a complete picture."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"lat":{"type":"number","description":"A point's latitude in decimal degrees, with lon"},
			"lon":{"type":"number","description":"A point's longitude in decimal degrees, with lat"},
			"radius_nm":{"type":"number","description":"A radius around the point in nautical miles, 1 to 250; 50 when omitted"},
			"callsign":{"type":"string","description":"An aircraft's callsign, as DAL682: asks that one aircraft. OpenSky cannot search by callsign"},
			"icao24":{"type":"string","description":"An aircraft's transponder address, as a9336d: asks that one aircraft"},
			"backend":{"type":"string","description":"adsbfi, the default, or opensky"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		flight_track_in(&args, &Endpoints::live(), unix_now()).await
	}
}

/// Where the feeds are asked. The real ones; a test gives its own.
pub(crate) struct Endpoints {
	pub adsbfi: String,
	pub opensky: String,
	pub openwaters: String,
	pub digitraffic: String,
	/// The pause between two requests to adsb.fi.
	pub adsb_pause: Duration,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			adsbfi: "https://opendata.adsb.fi/api".to_string(),
			opensky: "https://opensky-network.org/api".to_string(),
			openwaters: "https://ais.openwaters.io/v1".to_string(),
			digitraffic: "https://meri.digitraffic.fi/api/ais/v1".to_string(),
			adsb_pause: ADSB_PAUSE,
		}
	}
}

fn unix_now() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
}

/// What is asked of a flight feed.
#[derive(Debug, Clone, PartialEq)]
enum Spot {
	Around { lat: f64, lon: f64, radius_nm: f64 },
	Callsign(String),
	Hex(String),
}

impl Spot {
	/// What was asked, for the answer's first line.
	fn said(&self) -> String {
		match self {
			Self::Around {
				lat,
				lon,
				radius_nm,
			} => {
				format!("around {lat}, {lon} within {radius_nm} NM")
			}
			Self::Callsign(call) => format!("callsign {call}"),
			Self::Hex(hex) => format!("transponder {hex}"),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Feed {
	AdsbFi,
	OpenSky,
}

impl Feed {
	fn name(self) -> &'static str {
		match self {
			Self::AdsbFi => "adsb.fi",
			Self::OpenSky => "OpenSky",
		}
	}

	/// What the feed asks of whoever uses it.
	fn terms(self) -> &'static str {
		match self {
			Self::AdsbFi => {
				"adsb.fi open data (https://adsb.fi): for personal, non-commercial use, and it \
				 asks to be cited"
			}
			Self::OpenSky => {
				"OpenSky (https://opensky-network.org), which asks to be cited: with no account \
				 it answers the latest positions only and allows 400 credits' worth of requests a \
				 day"
			}
		}
	}
}

fn spot(args: &FlightTrackArgs) -> Result<Spot, ToolExecutionError> {
	let say = |what: &str| ToolExecutionError::other(what.to_string());
	if (args.lat.is_some() || args.lon.is_some())
		&& (args.callsign.is_some() || args.icao24.is_some())
	{
		return Err(say(
			"ask for a point (lat with lon), a callsign or an icao24, not two of them",
		));
	}
	if let (Some(lat), Some(lon)) = (args.lat, args.lon) {
		if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
			return Err(ToolExecutionError::other(format!(
				"lat is -90..=90 and lon is -180..=180, not {lat}, {lon}"
			)));
		}
		let radius_nm = args.radius_nm.unwrap_or(50.0);
		if !(1.0..=250.0).contains(&radius_nm) {
			return Err(ToolExecutionError::other(format!(
				"radius_nm is 1..=250, not {radius_nm}"
			)));
		}
		return Ok(Spot::Around {
			lat,
			lon,
			radius_nm,
		});
	}
	if args.lat.is_some() || args.lon.is_some() {
		return Err(say("a point needs both lat and lon"));
	}
	let both = args
		.callsign
		.as_deref()
		.is_some_and(|call| !call.trim().is_empty())
		&& args
			.icao24
			.as_deref()
			.is_some_and(|hex| !hex.trim().is_empty());
	if both {
		return Err(say("ask for a callsign or an icao24, not both"));
	}
	if let Some(icao24) = args.icao24.as_deref() {
		let hex = icao24.trim().to_ascii_lowercase();
		if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
			return Err(ToolExecutionError::other(format!(
				"icao24 is six hex digits, as a9336d, not {icao24:?}"
			)));
		}
		return Ok(Spot::Hex(hex));
	}
	if let Some(call) = args.callsign.as_deref() {
		let call = call.trim().to_uppercase();
		if call.is_empty()
			|| call.len() > 12
			|| !call
				.bytes()
				.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
		{
			return Err(ToolExecutionError::other(format!(
				"callsign is letters and digits, as DAL682, not {:?}",
				args.callsign.as_deref().unwrap_or_default()
			)));
		}
		return Ok(Spot::Callsign(call));
	}
	Err(say("give a point (lat with lon), a callsign or an icao24"))
}

fn feed(args: &FlightTrackArgs, spot: &Spot) -> Result<Feed, ToolExecutionError> {
	let named = args
		.backend
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.to_ascii_lowercase();
	let feed = match named.as_str() {
		"" | "auto" | "adsbfi" | "adsb.fi" | "adsb_fi" => Feed::AdsbFi,
		"opensky" => Feed::OpenSky,
		other => {
			return Err(ToolExecutionError::other(format!(
				"backend is adsbfi or opensky, not {other:?}"
			)));
		}
	};
	if feed == Feed::OpenSky && matches!(spot, Spot::Callsign(_)) {
		return Err(ToolExecutionError::other(
			"OpenSky has no search by callsign: give an icao24 or a point, or leave the backend \
			 at adsbfi",
		));
	}
	Ok(feed)
}

/// One aircraft as both feeds report it.
#[derive(Debug, Clone, Default)]
struct Aircraft {
	hex: String,
	call: String,
	reg: String,
	kind: String,
	operator: String,
	alt_ft: Option<f64>,
	on_ground: bool,
	speed_kt: Option<f64>,
	track: Option<f64>,
	climb_fpm: Option<f64>,
	squawk: String,
	emergency: String,
	lat: Option<f64>,
	lon: Option<f64>,
	distance_nm: Option<f64>,
	bearing: Option<f64>,
	/// How old the position report is, in seconds.
	age_s: Option<f64>,
}

/// One request to adsb.fi at a time, each the pause after the last.
static ADSB: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);

async fn adsbfi(
	endpoints: &Endpoints,
	spot: &Spot,
) -> Result<Vec<Aircraft>, ToolExecutionError> {
	let path = match spot {
		Spot::Around {
			lat,
			lon,
			radius_nm,
		} => {
			format!("/v3/lat/{lat}/lon/{lon}/dist/{}", radius_nm.round() as u32)
		}
		Spot::Callsign(call) => format!("/v2/callsign/{call}"),
		Spot::Hex(hex) => format!("/v2/hex/{hex}"),
	};
	let url = under(&endpoints.adsbfi, &path)?;
	let mut last = ADSB.lock().await;
	if let Some(read_at) = *last
		&& let Some(wait) = endpoints.adsb_pause.checked_sub(read_at.elapsed())
	{
		tokio::time::sleep(wait).await;
	}
	let answer = http::get(&url, "application/json", &[]).await;
	*last = Some(Instant::now());
	let found = http::json(&answer?)?;
	Ok(found["ac"]
		.as_array()
		.into_iter()
		.flatten()
		.map(adsbfi_aircraft)
		.collect())
}

fn adsbfi_aircraft(value: &Value) -> Aircraft {
	let number = |key: &str| value[key].as_f64().filter(|number| number.is_finite());
	let words = |key: &str| value[key].as_str().unwrap_or_default().trim().to_string();
	let (lat, lon) = match (number("lat"), number("lon")) {
		(Some(lat), Some(lon)) => (Some(lat), Some(lon)),
		_ => (None, None),
	};
	// How old a position is, when there is one.
	let age_s = lat.is_some().then_some(number("seen_pos")).flatten();
	Aircraft {
		hex: words("hex"),
		call: words("flight"),
		reg: words("r"),
		// What it is, as the feed describes the type, else the type's code.
		kind: if words("desc").is_empty() {
			words("t")
		} else {
			words("desc")
		},
		operator: words("ownOp"),
		alt_ft: number("alt_baro"),
		on_ground: words("alt_baro") == "ground",
		speed_kt: number("gs"),
		track: number("track"),
		climb_fpm: number("baro_rate").or_else(|| number("geom_rate")),
		squawk: words("squawk"),
		emergency: words("emergency"),
		lat,
		lon,
		distance_nm: number("dst"),
		bearing: number("dir"),
		age_s,
	}
}

/// The box around a point that holds its radius, as the four bounds OpenSky asks for: south,
/// west, north, east.
fn box_around(
	lat: f64,
	lon: f64,
	radius_nm: f64,
) -> Result<(f64, f64, f64, f64), ToolExecutionError> {
	let half_lat = radius_nm * NM_DEGREES;
	let half_lon = radius_nm * NM_DEGREES / lat.to_radians().cos().abs().max(1e-6);
	if lat - half_lat < -90.0
		|| lat + half_lat > 90.0
		|| lon - half_lon < -180.0
		|| lon + half_lon > 180.0
	{
		return Err(ToolExecutionError::other(
			"this radius reaches past a pole or past the 180th meridian, and OpenSky's box \
			 cannot: move the point, or leave the backend at adsbfi",
		));
	}
	Ok((
		lat - half_lat,
		lon - half_lon,
		lat + half_lat,
		lon + half_lon,
	))
}

async fn opensky(
	endpoints: &Endpoints,
	spot: &Spot,
	now: i64,
) -> Result<(Vec<Aircraft>, Option<String>), ToolExecutionError> {
	let mut url = under(&endpoints.opensky, "/states/all")?;
	url.query_pairs_mut().append_pair("extended", "1");
	if let Spot::Around {
		lat,
		lon,
		radius_nm,
	} = spot
	{
		let (south, west, north, east) = box_around(*lat, *lon, *radius_nm)?;
		url.query_pairs_mut().extend_pairs([
			("lamin", format!("{south:.4}")),
			("lomin", format!("{west:.4}")),
			("lamax", format!("{north:.4}")),
			("lomax", format!("{east:.4}")),
		]);
	}
	if let Spot::Hex(hex) = spot {
		url.query_pairs_mut().append_pair("icao24", hex);
	}
	let (answer, left) = http::counted(&url, "application/json", &[]).await?;
	if answer.status == 429 {
		return Err(ToolExecutionError::other(
			"OpenSky is limiting this address: with no account it allows 400 credits' worth of \
			 requests a day, and an account lifts it",
		));
	}
	let found = http::json(&answer)?;
	let heard = found["time"].as_i64().unwrap_or(now);
	let planes: Vec<Aircraft> = found["states"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|state| opensky_aircraft(state, heard, spot))
		.collect();
	Ok((planes, left))
}

fn opensky_aircraft(state: &Value, heard: i64, spot: &Spot) -> Option<Aircraft> {
	let row = state.as_array()?;
	let at = |index: usize| row.get(index).filter(|value| !value.is_null());
	let words = |index: usize| {
		at(index)
			.and_then(Value::as_str)
			.unwrap_or_default()
			.trim()
			.to_string()
	};
	let number = |index: usize| {
		at(index)
			.and_then(Value::as_f64)
			.filter(|number| number.is_finite())
	};
	let hex = words(0);
	if hex.is_empty() {
		return None;
	}
	let (lat, lon) = match (number(6), number(5)) {
		(Some(lat), Some(lon)) => (Some(lat), Some(lon)),
		_ => (None, None),
	};
	let (distance_nm, bearing) = match (spot, lat, lon) {
		(
			Spot::Around {
				lat: from,
				lon: from_lon,
				radius_nm,
			},
			Some(lat),
			Some(lon),
		) => {
			let (nm, bearing) = measure(*from, *from_lon, lat, lon);
			// The box's corners lie beyond the radius.
			if nm > radius_nm * 1.01 {
				return None;
			}
			(Some(nm), Some(bearing))
		}
		_ => (None, None),
	};
	Some(Aircraft {
		hex,
		call: words(1),
		kind: at(17)
			.and_then(Value::as_i64)
			.map(category)
			.unwrap_or_default(),
		on_ground: at(8) == Some(&Value::Bool(true)),
		alt_ft: number(7).map(|metres| metres * 3.28084),
		speed_kt: number(9).map(|ms| ms * 1.943844),
		track: number(10),
		climb_fpm: number(11).map(|ms| ms * 196.8504),
		squawk: words(14),
		emergency: if at(15) == Some(&Value::Bool(true)) {
			"special purpose indicator"
		} else {
			""
		}
		.to_string(),
		lat,
		lon,
		distance_nm,
		bearing,
		age_s: at(3)
			.and_then(Value::as_i64)
			.map(|position| (heard - position).max(0) as f64),
		..Aircraft::default()
	})
}

/// What OpenSky says an aircraft is, by the category its transponder declares.
fn category(code: i64) -> String {
	let words = match code {
		2 => "light",
		3 => "small",
		4 => "large",
		5 => "high-vortex large",
		6 => "heavy",
		7 => "high performance",
		8 => "rotorcraft",
		9 => "glider",
		10 => "lighter-than-air",
		11 => "parachutist",
		12 => "ultralight",
		14 => "unmanned aerial vehicle",
		15 => "space vehicle",
		16 => "emergency surface vehicle",
		17 => "service surface vehicle",
		18 => "point obstacle",
		19 => "cluster obstacle",
		20 => "line obstacle",
		_ => return String::new(),
	};
	format!("{words} (category {code})")
}

/// Nearest first, and an aircraft with no position after those with one.
fn nearest(a: &Aircraft, b: &Aircraft) -> std::cmp::Ordering {
	use std::cmp::Ordering;
	match (a.distance_nm, b.distance_nm) {
		(Some(x), Some(y)) => x.total_cmp(&y),
		(None, None) => Ordering::Equal,
		(None, Some(_)) => Ordering::Greater,
		(Some(_), None) => Ordering::Less,
	}
}

fn described(plane: &Aircraft) -> String {
	let mut parts = vec![if plane.call.is_empty() {
		plane.hex.clone()
	} else {
		plane.call.clone()
	}];
	for words in [&plane.reg, &plane.kind, &plane.operator] {
		if !words.is_empty() {
			parts.push(words.clone());
		}
	}
	if matches!(plane.squawk.as_str(), "7500" | "7600" | "7700") {
		parts.push(format!("squawk {}", plane.squawk));
	}
	if !plane.emergency.is_empty() && plane.emergency != "none" {
		parts.push(format!("emergency: {}", plane.emergency));
	}
	if plane.on_ground {
		parts.push("on the ground".to_string());
	} else {
		if let Some(feet) = plane.alt_ft {
			parts.push(format!("{} ft", grouped(feet)));
		}
		if let Some(knots) = plane.speed_kt {
			parts.push(format!("{} kt", knots.round()));
		}
		if let Some(track) = plane.track {
			parts.push(format!("track {track:.0}°"));
		}
		match plane.climb_fpm {
			Some(rate) if rate >= 64.0 => {
				parts.push(format!("climbing {} ft/min", grouped(rate)))
			}
			Some(rate) if rate <= -64.0 => {
				parts.push(format!("descending {} ft/min", grouped(-rate)));
			}
			_ => {}
		}
	}
	parts.push(match (plane.lat, plane.lon) {
		(Some(lat), Some(lon)) => format!("{lat:.4}, {lon:.4}"),
		_ => "no position reported".to_string(),
	});
	if let (Some(nm), Some(bearing)) = (plane.distance_nm, plane.bearing) {
		parts.push(format!("{} NM at bearing {bearing:.0}°", tight(nm)));
	}
	if let (Some(_), Some(seconds)) = (plane.lat, plane.age_s) {
		parts.push(format!("reported {} ago", brief(seconds)));
	}
	parts.join(" · ")
}

pub(crate) async fn flight_track_in(
	args: &FlightTrackArgs,
	endpoints: &Endpoints,
	now: i64,
) -> Result<String, ToolExecutionError> {
	let spot = spot(args)?;
	let feed = feed(args, &spot)?;
	let (mut planes, left) = match feed {
		Feed::AdsbFi => (adsbfi(endpoints, &spot).await?, None),
		Feed::OpenSky => opensky(endpoints, &spot, now).await?,
	};
	planes.sort_by(nearest);
	let single = !matches!(spot, Spot::Around { .. });
	let mut out = format!(
		"flight_track: {} · {} · asked {}\n",
		spot.said(),
		feed.name(),
		dates::stamp(now)
	);
	match planes.len() {
		0 if single => out.push_str(&format!(
			"no aircraft answered {} just now: it may be out of range of {}'s receivers, or not \
			 one the feed has heard\n",
			spot.said(),
			feed.name()
		)),
		0 => out.push_str(
			"no aircraft in that radius just now: the sky there may be quiet, or the feed's \
			 receivers may not reach it\n",
		),
		1 if single => out.push_str("1 aircraft\n"),
		total => out.push_str(&format!(
			"{total} aircraft, nearest first{}\n",
			if total > MOST_AIRCRAFT {
				format!(", the nearest {MOST_AIRCRAFT} shown")
			} else {
				String::new()
			}
		)),
	}
	for (index, plane) in planes.iter().take(MOST_AIRCRAFT).enumerate() {
		out.push_str(&format!("{}. {}\n", index + 1, described(plane)));
	}
	out.push_str(FLIGHT_HEARD);
	out.push('\n');
	out.push_str(feed.terms());
	if let Some(left) = left {
		out.push_str(&format!(", {left} of them left"));
	}
	Ok(out)
}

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
struct Sea {
	south: f64,
	west: f64,
	north: f64,
	east: f64,
	asked: String,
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
	fn circle(&self) -> (f64, f64, f64) {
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
fn seconds(text: &str) -> Option<i64> {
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
fn spelled(seconds: i64) -> String {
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
struct Point {
	lat: f64,
	lon: f64,
	seen: i64,
	speed_kt: Option<f64>,
	course: Option<f64>,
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
fn sample(points: &[Point], most: usize) -> Vec<Point> {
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

// ---------------------------------------------------------------------------------------
// What both use
// ---------------------------------------------------------------------------------------

/// The great-circle distance in nautical miles, and the bearing in degrees from the first point
/// to the second.
fn measure(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> (f64, f64) {
	let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
	let north = p2 - p1;
	let east = (lon2 - lon1).to_radians();
	let h = (north / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (east / 2.0).sin().powi(2);
	let distance = 2.0 * 3_440.065 * h.sqrt().asin();
	let y = east.sin() * p2.cos();
	let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * east.cos();
	(distance, (y.atan2(x).to_degrees() + 360.0) % 360.0)
}

/// An AIS navigational status in words. The numbers 9 to 15 are not defined, and say nothing.
fn nav_status(code: Option<i64>) -> &'static str {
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
fn ship_type(code: Option<i64>) -> String {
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

/// A count with its noun.
fn counted(count: usize, one: &str, many: &str) -> String {
	match count {
		1 => format!("1 {one}"),
		_ => format!("{count} {many}"),
	}
}

/// How long ago, in the unit that reads best.
fn ago(seconds: i64) -> Option<String> {
	match seconds {
		..0 => None,
		0..=59 => Some(format!("{seconds} s ago")),
		60..=3_599 => Some(format!("{} min ago", seconds / 60)),
		3_600..=86_399 => Some(format!("{} h ago", seconds / 3_600)),
		_ => Some(format!("{} d ago", seconds / DAY)),
	}
}

/// Seconds under a minute to a tenth, then in the unit that reads best.
fn brief(seconds: f64) -> String {
	match seconds {
		s if s < 10.0 => format!("{s:.1} s"),
		s if s < 60.0 => format!("{s:.0} s"),
		s if s < 3_600.0 => format!("{:.0} min", s / 60.0),
		s => format!("{:.1} h", s / 3_600.0),
	}
}

/// One decimal, and none when it is zero.
fn tight(value: f64) -> String {
	let text = format!("{value:.1}");
	text.strip_suffix(".0").unwrap_or(&text).to_string()
}

/// A number rounded to a whole one, with a comma every three digits.
fn grouped(value: f64) -> String {
	let digits = format!("{:.0}", value.abs());
	let mut out = String::new();
	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index) % 3 == 0 {
			out.push(',');
		}
		out.push(digit);
	}
	if value < 0.0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;

	/// 2026-12-06T02:03:00Z.
	const NOW: i64 = 1_796_522_580;
	const STAMP: &str = "2026-12-06T02:03:00Z";

	fn at(base: &str) -> Endpoints {
		Endpoints {
			adsbfi: base.to_string(),
			opensky: base.to_string(),
			openwaters: base.to_string(),
			digitraffic: base.to_string(),
			adsb_pause: Duration::ZERO,
		}
	}

	fn asked(seen: &standin::Seen) -> Vec<String> {
		seen.lock()
			.unwrap_or_else(|error| error.into_inner())
			.clone()
	}

	fn around(backend: Option<&str>) -> FlightTrackArgs {
		FlightTrackArgs {
			lat: Some(38.95),
			lon: Some(-94.65),
			radius_nm: Some(50.0),
			callsign: None,
			icao24: None,
			backend: backend.map(str::to_string),
		}
	}

	/// Three aircraft as adsb.fi answered a radius, in the feed's own order.
	const ADSBFI: &str = r#"{"ac":[
{"hex":"a1b2c3","type":"adsb_icao","flight":"TEST123 ","r":"N123AB","t":"H25B","desc":"HAWKER BEECHCRAFT Hawker 750/850","dbFlags":8,"alt_baro":38000,"alt_geom":38550,"gs":351.3,"track":186.54,"baro_rate":-64,"squawk":"2471","emergency":"none","category":"A2","lat":39.295166,"lon":-94.734928,"nic":9,"rc":75,"seen_pos":0.347,"messages":66988,"seen":0.0,"rssi":-8.6,"dst":21.119,"dir":349.2},
{"hex":"c3d4e5","flight":"TEST456 ","r":"N456CD","t":"H500","desc":"HUGHES 500","ownOp":"A CITY POLICE DEPARTMENT","alt_baro":1875,"gs":115.7,"track":219.74,"geom_rate":192,"squawk":"0372","emergency":"none","lat":39.076035,"lon":-94.5524,"seen_pos":0.243,"dst":8.833,"dir":12.4},
{"hex":"f6a7b8","flight":"TEST789 ","r":"N789EF","t":"C172","desc":"CESSNA 172","alt_baro":"ground","gs":0.0,"track":0.0,"squawk":"1200","emergency":"none","lat":39.1,"lon":-94.7,"seen_pos":1.2,"dst":2.0,"dir":100.0},
{"hex":"0d0e0f","flight":"EMERG   ","r":"N000XY","t":"TBM9","alt_baro":6500,"gs":180.0,"track":45.0,"squawk":"7700","emergency":"general","seen_pos":40.0}
],"msg":"No error","now":1796522580,"total":4}"#;

	const OPENSKY: &str = r#"{"time":1796522580,"states":[
["ac4963","TEST682  ","United States",1796522568,1796522569,-94.4718,38.9404,10363.2,false,208.93,295.68,0,null,10584.18,"7152",false,0,4],
["ac7d90","TEST453 ","United States",null,1796522581,null,null,3154.68,false,161.37,249.08,-2.93,null,3185.16,"4452",false,0,3],
["aa11bb","TEST999 ","United States",1796522595,1796522599,-95.9,39.5,1000,false,100,10,0,null,1000,"1200",false,0,1]
]}"#;

	#[tokio::test]
	async fn aircraft_around_a_point_are_read_from_adsbfi_nearest_first() {
		let (base, seen) = standin::serve(vec![standin::route(
			"/v3/lat/38.95/lon/-94.65/dist/50",
			200,
			"application/json",
			ADSBFI,
		)]);
		let out = flight_track_in(&around(None), &at(&base), NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"flight_track: around 38.95, -94.65 within 50 NM · adsb.fi · asked {STAMP}"
			)
		);
		assert_eq!(lines[1], "4 aircraft, nearest first");
		assert_eq!(
			lines[2],
			"1. TEST789 · N789EF · CESSNA 172 · on the ground · 39.1000, -94.7000 · 2 NM at \
			 bearing 100° · reported 1.2 s ago"
		);
		assert_eq!(
			lines[3],
			"2. TEST456 · N456CD · HUGHES 500 · A CITY POLICE DEPARTMENT · 1,875 ft · 116 kt · \
			 track 220° · climbing 192 ft/min · 39.0760, -94.5524 · 8.8 NM at bearing 12° · \
			 reported 0.2 s ago"
		);
		assert_eq!(
			lines[4],
			"3. TEST123 · N123AB · HAWKER BEECHCRAFT Hawker 750/850 · 38,000 ft · 351 kt · track \
			 187° · descending 64 ft/min · 39.2952, -94.7349 · 21.1 NM at bearing 349° · reported \
			 0.3 s ago"
		);
		// One with no position comes last, and its emergency is said.
		assert_eq!(
			lines[5],
			"4. EMERG · N000XY · TBM9 · squawk 7700 · emergency: general · 6,500 ft · 180 kt · track \
			 45° · no position reported"
		);
		assert!(lines[6].starts_with("what receivers heard"), "{out}");
		assert!(
			lines[7].starts_with(
				"adsb.fi open data (https://adsb.fi): for personal, \
				 non-commercial use"
			),
			"{out}"
		);
		assert_eq!(lines.len(), 8, "{out}");
		let requests = asked(&seen);
		assert!(
			requests[0].starts_with("GET /v3/lat/38.95/lon/-94.65/dist/50 HTTP/1.1 | "),
			"{requests:?}"
		);
	}

	#[tokio::test]
	async fn one_aircraft_is_found_by_its_address_or_its_callsign_and_none_is_said() {
		let (base, seen) = standin::serve(vec![
			standin::route("/v2/hex/a1b2c3", 200, "application/json", ADSBFI),
			standin::route(
				"/v2/callsign/NOPE1",
				200,
				"application/json",
				r#"{"ac":[],"msg":"No error","now":1796522580,"total":0}"#,
			),
		]);
		let endpoints = at(&base);
		let by_hex = FlightTrackArgs {
			icao24: Some(" A1B2C3 ".to_string()),
			..Default::default()
		};
		let out = flight_track_in(&by_hex, &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!("flight_track: transponder a1b2c3 · adsb.fi · asked {STAMP}")
		);
		assert_eq!(lines[1], "4 aircraft, nearest first");
		let by_call = FlightTrackArgs {
			callsign: Some("nope1".to_string()),
			..Default::default()
		};
		let out = flight_track_in(&by_call, &endpoints, NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains(
				"flight_track: callsign NOPE1 · adsb.fi · asked {STAMP}\nno aircraft answered \
				 callsign NOPE1 just now: it may be out of range of adsb.fi's receivers, or not \
				 one the feed has heard\n"
			.replace("{STAMP}", STAMP)
			.as_str()
		) && out.ends_with("asks to be cited"),
			"{out}"
		);
		let requests = asked(&seen);
		assert!(
			requests[0].starts_with("GET /v2/hex/a1b2c3 HTTP/1.1 | ")
				&& requests[1].starts_with("GET /v2/callsign/NOPE1 HTTP/1.1 | "),
			"{requests:?}"
		);
	}

	#[tokio::test]
	async fn opensky_is_asked_for_a_box_around_the_point_and_its_units_are_read() {
		let (base, seen) = standin::serve(vec![
			standin::route("/states/all", 200, "application/json", OPENSKY)
				.with_header("x-rate-limit-remaining", "396"),
		]);
		let out = flight_track_in(&around(Some("OpenSky")), &at(&base), NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"flight_track: around 38.95, -94.65 within 50 NM · OpenSky · asked {STAMP}"
			)
		);
		// The third state is farther from the point than the radius asked for.
		assert_eq!(lines[1], "2 aircraft, nearest first");
		assert_eq!(
			lines[2],
			"1. TEST682 · large (category 4) · 34,000 ft · 406 kt · track 296° · 38.9404, \
			 -94.4718 · 8.3 NM at bearing 94° · reported 12 s ago"
		);
		assert_eq!(
			lines[3],
			"2. TEST453 · small (category 3) · 10,350 ft · 314 kt · track 249° · descending 577 \
			 ft/min · no position reported"
		);
		assert!(
			out.ends_with("allows 400 credits' worth of requests a day, 396 of them left"),
			"{out}"
		);
		let requests = asked(&seen);
		assert!(
			requests[0].starts_with(
				"GET /states/all?extended=1&lamin=38.1167&lomin=-95.7215&lamax=39.7833&\
				 lomax=-93.5785 HTTP/1.1 | "
			),
			"{requests:?}"
		);

		// One aircraft by its address, and no box.
		let (base, seen) = standin::serve(vec![standin::route(
			"/states/all",
			200,
			"application/json",
			OPENSKY,
		)]);
		let by_hex = FlightTrackArgs {
			icao24: Some("ac4963".to_string()),
			backend: Some("opensky".to_string()),
			..Default::default()
		};
		let out = flight_track_in(&by_hex, &at(&base), NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		// With no point there is no distance to measure, and no radius to cut by.
		assert!(
			out.contains(
				"3 aircraft, nearest first\n1. TEST682 · large (category 4) · 34,000 ft · \
						  406 kt · track 296° · 38.9404, -94.4718 · reported 12 s ago\n"
			),
			"{out}"
		);
		assert!(
			asked(&seen)[0]
				.starts_with("GET /states/all?extended=1&icao24=ac4963 HTTP/1.1 | "),
			"{:?}",
			asked(&seen)
		);
	}

	#[tokio::test]
	async fn what_a_flight_feed_cannot_be_asked_is_said_before_anything_is_sent() {
		let errors = [
			(
				FlightTrackArgs::default(),
				"give a point (lat with lon), a callsign or an icao24",
			),
			(
				FlightTrackArgs {
					lat: Some(38.95),
					..Default::default()
				},
				"a point needs both lat and lon",
			),
			(
				FlightTrackArgs {
					lat: Some(95.0),
					lon: Some(0.0),
					..Default::default()
				},
				"lat is -90..=90 and lon is -180..=180, not 95, 0",
			),
			(
				around(Some("flightradar")),
				"backend is adsbfi or opensky, not \"flightradar\"",
			),
			(
				FlightTrackArgs {
					lat: Some(38.95),
					lon: Some(-94.65),
					callsign: Some("DAL682".to_string()),
					..Default::default()
				},
				"not two of them",
			),
			(
				FlightTrackArgs {
					radius_nm: Some(300.0),
					lat: Some(38.95),
					lon: Some(-94.65),
					..Default::default()
				},
				"radius_nm is 1..=250, not 300",
			),
			(
				FlightTrackArgs {
					icao24: Some("a1b2".to_string()),
					..Default::default()
				},
				"icao24 is six hex digits, as a9336d, not \"a1b2\"",
			),
			(
				FlightTrackArgs {
					callsign: Some("DAL 682; drop".to_string()),
					..Default::default()
				},
				"callsign is letters and digits, as DAL682, not \"DAL 682; drop\"",
			),
			(
				FlightTrackArgs {
					callsign: Some("DAL682".to_string()),
					backend: Some("opensky".to_string()),
					..Default::default()
				},
				"OpenSky has no search by callsign",
			),
			(
				FlightTrackArgs {
					lat: Some(89.9),
					lon: Some(0.0),
					backend: Some("opensky".to_string()),
					..Default::default()
				},
				"this radius reaches past a pole",
			),
		];
		// Nothing is sent: no stand-in is running, so a request would fail another way.
		let endpoints = at("http://127.0.0.1:9");
		for (args, said) in errors {
			let refused = flight_track_in(&args, &endpoints, NOW)
				.await
				.expect_err("refused")
				.to_string();
			assert!(refused.contains(said), "{said:?} against {refused}");
		}
		let limited = standin::serve(vec![standin::route(
			"/states/all",
			429,
			"application/json",
			"{}",
		)]);
		let refused = flight_track_in(&around(Some("opensky")), &at(&limited.0), NOW)
			.await
			.expect_err("limited")
			.to_string();
		assert!(
			refused.contains(
				"OpenSky is limiting this address: with no account it allows 400 \
							  credits' worth of requests a day"
			),
			"{refused}"
		);
	}

	#[tokio::test]
	async fn adsbfi_is_asked_no_faster_than_it_allows() {
		let (base, seen) = standin::serve(vec![standin::route(
			"/v2/hex/a1b2c3",
			200,
			"application/json",
			ADSBFI,
		)]);
		let endpoints = Endpoints {
			adsb_pause: Duration::from_millis(300),
			..at(&base)
		};
		let by_hex = FlightTrackArgs {
			icao24: Some("a1b2c3".to_string()),
			..Default::default()
		};
		let started = Instant::now();
		for _ in 0..2 {
			let _ = flight_track_in(&by_hex, &endpoints, NOW).await;
		}
		assert!(
			started.elapsed() >= endpoints.adsb_pause,
			"{:?}",
			started.elapsed()
		);
		assert_eq!(asked(&seen).len(), 2);
	}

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

	#[test]
	fn the_arithmetic_of_positions_and_the_words_of_a_ship_are_read_right() {
		// Kansas City to St. Louis is about 208 NM on a bearing of 97°, and London to New York
		// about 3,000 NM on 288°.
		let (nm, bearing) = measure(39.1, -94.6, 38.6, -90.2);
		assert!((nm - 208.0).abs() < 1.5, "{nm}");
		assert!((bearing - 97.0).abs() < 1.5, "{bearing}");
		let (nm, bearing) = measure(51.5, -0.1, 40.7, -74.0);
		assert!((nm - 3_000.0).abs() < 20.0, "{nm}");
		assert!((bearing - 288.0).abs() < 1.5, "{bearing}");
		assert_eq!(
			box_around(38.95, -94.65, 50.0).unwrap().0,
			38.11666666666667
		);
		assert!(box_around(89.95, 0.0, 50.0).is_err());
		assert!(box_around(0.0, 179.95, 50.0).is_err());
		assert_eq!(grouped(38_000.4), "38,000");
		assert_eq!(grouped(1875.0), "1,875");
		assert_eq!(tight(21.119), "21.1");
		assert_eq!(tight(2.0), "2");
		assert_eq!(brief(0.347), "0.3 s");
		assert_eq!(brief(12.0), "12 s");
		assert_eq!(ago(3 * 3_600 + 60).as_deref(), Some("3 h ago"));
		assert_eq!(nav_status(Some(5)), "moored");
		assert_eq!(nav_status(Some(12)), "");
		assert_eq!(ship_type(Some(52)), "tug (type 52)");
		assert_eq!(ship_type(Some(89)), "cargo (type 89)");
		assert_eq!(ship_type(None), "");
		assert_eq!(seconds("6h"), Some(21_600));
		assert_eq!(seconds("90"), Some(90));
		assert_eq!(seconds("all"), None);
		assert_eq!(spelled(DAY * 3), "3 d");
		assert_eq!(spelled(90), "90 s");
		assert_eq!(category(4), "large (category 4)");
		assert_eq!(category(1), "");
		let points: Vec<Point> = (0..25)
			.map(|index| Point {
				lat: index as f64,
				lon: 0.0,
				seen: index as i64,
				speed_kt: None,
				course: None,
			})
			.collect();
		let shown = sample(&points, MOST_POINTS);
		assert_eq!(shown.len(), MOST_POINTS);
		assert_eq!((shown[0].seen, shown[MOST_POINTS - 1].seen), (0, 24));
		// A box's circle reaches its corners and no further.
		let sea = Sea {
			south: 59.9,
			west: 24.8,
			north: 60.2,
			east: 25.2,
			asked: String::new(),
		};
		let (latitude, longitude, radius) = sea.circle();
		assert_eq!((latitude, longitude), (60.05, 25.0));
		assert!((radius - 20.47).abs() < 0.01, "{radius}");
	}

	/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_flight_track`
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_flight_track() {
		let endpoints = Endpoints::live();
		let started = Instant::now();
		let planes = flight_track_in(&around(None), &endpoints, unix_now())
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- adsb.fi, {:?}\n{planes}", started.elapsed());
		let started = Instant::now();
		let planes = flight_track_in(&around(Some("opensky")), &endpoints, unix_now())
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- OpenSky, {:?}\n{planes}", started.elapsed());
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
