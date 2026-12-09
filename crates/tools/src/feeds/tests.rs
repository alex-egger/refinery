use super::air::{box_around, category};
use super::sea::{MOST_POINTS, Point, Sea, nav_status, sample, seconds, ship_type, spelled};
use super::*;
use crate::http::standin;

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
