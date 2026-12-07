//! The `summary` action: every quick layer's flags in one answer, without the full tables.
//!
//! The quick layers are the ones that read files and `/proc` only: `listeners`, `processes`,
//! `persistence`, `accounts`, `boot` and `trust`. `logins`, `changes` and `packages` are the
//! fuller calls to make, and `packages` in particular is named, not run: its integrity checks
//! are the slow ones.

use super::common::Layer;
use super::{accounts, boot, listeners, persistence, processes, trust};

/// How many flagged rows of one layer the summary shows; the rest are counted.
const FLAGS_SHOWN: usize = 8;

/// The quick layers and their flags, as the summary's rows.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("summary");
	let mut named = 0usize;
	for quick in [
		listeners::read().await,
		processes::read().await,
		persistence::read().await,
		accounts::read().await,
		boot::read().await,
		trust::read().await,
	] {
		let flags = quick.flagged();
		let count = if flags.is_empty() {
			"nothing".to_string()
		} else {
			flags.len().to_string()
		};
		layer
			.rows
			.push(format!("{} · {} out of the ordinary", quick.name, count));
		for flag in flags.iter().take(FLAGS_SHOWN) {
			layer.rows.push(format!("  {flag}"));
		}
		if flags.len() > FLAGS_SHOWN {
			layer.rows.push(format!(
				"  (+ {} more in the full {} call)",
				flags.len() - FLAGS_SHOWN,
				quick.name
			));
		}
		for gap in &quick.gaps {
			layer.gaps.push(format!("{}: {gap}", quick.name));
		}
		named += 1;
	}
	layer.gaps.push(
		"logins, changes and packages were not run: they are the fuller calls, and `packages` \
		 names the distribution's own check"
			.to_string(),
	);
	layer.said = format!(
		"the flags of {named} quick layers; the full tables are in each layer's own call"
	);
	layer
}
