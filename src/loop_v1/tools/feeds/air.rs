//! `flight_track`: the aircraft public receivers reported, adsb.fi by default and OpenSky
//! second.

use std::time::{Duration, Instant};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Endpoints, brief, grouped, measure, tight, unix_now};
use crate::loop_v1::tools::{dates, http, osint_lookup::under};

/// The most aircraft one answer lists.
const MOST_AIRCRAFT: usize = 100;

/// One nautical mile, in degrees of latitude.
const NM_DEGREES: f64 = 1.0 / 60.0;

/// adsb.fi answers the public once a second.
pub(super) const ADSB_PAUSE: Duration = Duration::from_secs(1);

const FLIGHT_HEARD: &str = "what receivers heard when they were asked, and not a complete \
                            picture: an aircraft out of range of the feed's receivers, or \
                            transmitting no position, is not in it";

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
pub(super) fn box_around(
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
pub(super) fn category(code: i64) -> String {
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

#[cfg(test)]
mod tests;
