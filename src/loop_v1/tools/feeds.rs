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
//!
//! Submodules: [`air`], the aircraft, and [`sea`], the vessels.

mod air;
mod sea;

pub use air::FlightTrack;
pub use sea::ShipTrack;

use self::air::ADSB_PAUSE;
use std::time::Duration;

/// A day, in seconds.
const DAY: i64 = 86_400;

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
	use super::air::{box_around, category};
	use super::sea::{
		MOST_POINTS, Point, Sea, nav_status, sample, seconds, ship_type, spelled,
	};
	use super::*;
	use crate::loop_v1::tools::http::standin;

	/// 2026-12-06T02:03:00Z.
	pub(super) const NOW: i64 = 1_796_522_580;
	pub(super) const STAMP: &str = "2026-12-06T02:03:00Z";

	pub(super) fn at(base: &str) -> Endpoints {
		Endpoints {
			adsbfi: base.to_string(),
			opensky: base.to_string(),
			openwaters: base.to_string(),
			digitraffic: base.to_string(),
			adsb_pause: Duration::ZERO,
		}
	}

	pub(super) fn asked(seen: &standin::Seen) -> Vec<String> {
		seen.lock()
			.unwrap_or_else(|error| error.into_inner())
			.clone()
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
}
