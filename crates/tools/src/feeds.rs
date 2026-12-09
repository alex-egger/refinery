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
//! Submodules: air, the aircraft, and sea, the vessels.

mod air;
mod sea;

pub use air::FlightTrack;
pub use sea::ShipTrack;

use self::air::ADSB_PAUSE;
use std::time::Duration;

/// A day, in seconds.
const DAY: i64 = 86_400;

/// Where the feeds are asked. The real ones; a test gives its own.
pub struct Endpoints {
	pub adsbfi: String,
	pub opensky: String,
	pub openwaters: String,
	pub digitraffic: String,
	/// The pause between two requests to adsb.fi.
	pub adsb_pause: Duration,
}

impl Endpoints {
	pub fn live() -> Self {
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
mod tests;
