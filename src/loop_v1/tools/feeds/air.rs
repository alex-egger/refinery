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
mod tests {
	use super::super::tests::{NOW, STAMP, asked, at};
	use super::*;
	use crate::loop_v1::tools::http::standin;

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
}
