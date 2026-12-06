//! The wargame: a scenario read from `wargames/<name>.toml`, its sides run as briefed runs, a
//! state machine the referee rules move by move, and the log the whole thing leaves behind.
//!
//! Nothing a game does plans a real operation: every side's instructions carry the rules that
//! say so, a move is an argument in a game, and the game is not a forecast. The ground truth of
//! a scenario never reaches a side's context; the referee is the person at the table, or — when
//! a tab hands its tables over with `/game auto` — the white-cell leaf under [`engine`]. The
//! seam for the TUI is [`engine::GameHandle`] — events to await, and rulings to hand in — and
//! the per-tab state the commands and the loop share lives under [`tabs`].

pub(crate) mod cli;
pub(crate) mod log;
// The game's machinery is the seam the TUI takes: `/wargame` starts a game through `tabs`,
// the loop awaits the machine's events through it, and `/game` rules, ends, logs and exports.
// What only the machine's own tests still reach — the headless referee, a run's spare arms —
// has its unused-in-a-lib-build warnings stilled here, in one place each.
#[allow(
	dead_code,
	reason = "the headless referee and the spare run arms stay for the tests"
)]
pub(crate) mod briefing;
#[allow(
	dead_code,
	reason = "the headless referee and the spare run arms stay for the tests"
)]
pub(crate) mod engine;
#[allow(
	dead_code,
	reason = "the headless referee and the spare run arms stay for the tests"
)]
pub(crate) mod scenario;
#[allow(
	dead_code,
	reason = "the headless referee and the spare run arms stay for the tests"
)]
pub(crate) mod tabs;
#[allow(
	dead_code,
	reason = "the headless referee and the spare run arms stay for the tests"
)]
pub(crate) mod tools;

/// `refinery wargame`: the command's code is the process's.
pub fn run_wargame_cli(args: &[String]) -> std::process::ExitCode {
	cli::run(args)
}

#[cfg(test)]
mod tests {
	/// The three shipped scenarios parse: they are the format's worked examples.
	#[test]
	fn the_shipped_scenarios_parse() {
		for name in ["strait", "berlin-1961", "grid"] {
			let scenario = super::scenario::load(
				crate::loop_v1::tools::workspace::WORKSPACE_ROOT.as_path(),
				name,
			)
			.unwrap_or_else(|error| panic!("{name}: {error}"));
			assert!(!scenario.title.is_empty(), "{name}");
			assert!(scenario.sides.len() >= 2, "{name}");
			assert!(
				!scenario
					.situation
					.to_ascii_lowercase()
					.contains("ground_truth"),
				"{name}: the situation is not the referee's note"
			);
		}
	}

	/// The strait game is the sensor-to-effector loop in the scenario's own words: both sides
	/// speak of find, fix, track, target, engage and assess, and no real name is in it.
	#[test]
	fn the_strait_scenario_is_built_around_the_loop() {
		let scenario = super::scenario::load(
			crate::loop_v1::tools::workspace::WORKSPACE_ROOT.as_path(),
			"strait",
		)
		.expect("parsed");
		for word in ["find", "fix", "track", "target", "engage", "assess"] {
			assert!(
				scenario.situation.to_ascii_lowercase().contains(word),
				"the situation names {word}"
			);
		}
		for side in &scenario.sides {
			let said = format!(
				"{} {} {} {}",
				side.objective, side.can, side.cannot, side.private_brief
			)
			.to_ascii_lowercase();
			assert!(
				["find", "fix", "track", "target", "engage", "assess"]
					.iter()
					.any(|word| said.contains(word)),
				"{} speaks of its loop: {said}",
				side.id
			);
		}
		assert!(
			scenario.ground_truth.is_some(),
			"the referee holds a reading"
		);
	}

	/// Nothing in a shipped scenario reads as a real, current adversary: no real nation, base,
	/// unit or operation is named, and the historical game says so.
	#[test]
	fn the_shipped_scenarios_name_nothing_real_to_plan_against() {
		let real = [
			"taiwan", "hormuz", "crimea", "ukraine", "russia", "china", "iran", "israel",
			"gaza", "yemen", "korea", "nato", "kuriles", "baltic",
		];
		for name in ["strait", "grid"] {
			let scenario = super::scenario::load(
				crate::loop_v1::tools::workspace::WORKSPACE_ROOT.as_path(),
				name,
			)
			.expect("parsed");
			let said = format!(
				"{} {} {}",
				scenario.situation,
				scenario.title,
				scenario
					.sides
					.iter()
					.map(|side| {
						format!(
							"{} {} {} {}",
							side.name, side.objective, side.can, side.cannot
						)
					})
					.collect::<Vec<_>>()
					.join(" ")
			)
			.to_ascii_lowercase();
			for word in real {
				assert!(!said.contains(word), "{name} names {word}");
			}
		}
		// The historical game names its history, and says the record stops where it stops.
		let berlin = super::scenario::load(
			crate::loop_v1::tools::workspace::WORKSPACE_ROOT.as_path(),
			"berlin-1961",
		)
		.expect("parsed");
		assert!(berlin.situation.contains("1961"), "the game is dated");
		assert!(
			berlin.situation.contains("record stops"),
			"{}",
			berlin.situation
		);
	}
}
