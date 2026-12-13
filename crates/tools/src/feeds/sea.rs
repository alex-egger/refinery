//! `ship_track`: the vessels public receivers reported, Open Waters by default and
//! Digitraffic for the Baltic.
//!
//! One concern a file: what both feeds share here — the box, the vessel, the track point, the
//! answer and the AIS words — then the tool under [`tool`], the Open Waters feed under
//! [`openwaters`], the Digitraffic feed under [`digitraffic`], the answer's text under
//! [`text`], and the tests beside them under `tests`.

mod digitraffic;
mod openwaters;
mod text;
mod tool;

#[cfg(test)]
mod tests;

pub use tool::ShipTrack;

use super::DAY;

/// The most positions one track shows.
pub(super) const MOST_POINTS: usize = 12;

/// One kilometre, in degrees of latitude.
const KM_DEGREES: f64 = 111.32;

/// A vessel moving at this many knots or more is under way. Open Waters calls one under a knot
/// stationary, and keeps it for seven days.
const UNDER_WAY: f64 = 1.0;

/// AIS marks a value it does not have with its largest number.
const NO_SPEED: f64 = 102.3;

const NO_COURSE: f64 = 360.0;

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
		/// The vessel asked of.
		mmsi: String,
		points: Vec<Point>,
		attribution: Vec<String>,
		note: Option<String>,
	},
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
