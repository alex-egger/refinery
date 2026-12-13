//! Vim Normal mode key handling, count prefixes, character-find chords, and operator motions.
//!
//! Submodules:
//! - [`pending`]: The argument of a waiting chord (`r`/`f`/`F`/`t`/`T`/`Z`), the `Ctrl` shortcuts,
//!   Enter, numeric counts, and the `g` prefix.
//! - [`edits`]: Keys that leave Normal mode, arm an operator, edit immediately, plus the
//!   `d`/`c`/`y` + motion span machinery.
//! - [`motions`]: Cursor motions (`h l j k w b e 0 ^ $ G % /` and their arrow-key aliases).

mod edits;
mod motions;
mod pending;

use crossterm::event::{KeyEvent, KeyModifiers};

use super::{Composer, ComposerAction};

impl Composer {
	pub(super) fn handle_normal_key(&mut self, key: KeyEvent) -> ComposerAction {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let alt = key.modifiers.contains(KeyModifiers::ALT);
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);

		// Stage order is load-bearing: a chord waiting for its argument consumes the key before
		// any shortcut, count digit, or fresh Normal-mode binding is allowed to see it.
		if let Some(action) = self.handle_pending_argument(key, ctrl) {
			return action;
		}
		if ctrl {
			return self.handle_ctrl_key(key);
		}
		if let Some(action) = self.handle_enter_key(key, alt, shift) {
			return action;
		}
		if self.accumulate_count(key) {
			return ComposerAction::None;
		}
		if let Some(action) = self.handle_g_prefix(key) {
			return action;
		}
		if let Some(action) = self.handle_operator_pending(key) {
			return action;
		}

		let count = self.pending.effective_count();
		let had_explicit_count = self.pending.count.is_some();

		// The four key groups are disjoint, so asking them in turn is the original single `match`
		// in a different shape: the first group that claims the key wins.
		if self.handle_mode_switch_key(key.code, count)
			|| self.handle_operator_prefix_key(key.code)
			|| self.handle_edit_key(key.code, count)
			|| self.handle_motion_key(key.code, count, had_explicit_count)
		{
			return ComposerAction::None;
		}

		self.pending.clear();
		ComposerAction::None
	}
}
