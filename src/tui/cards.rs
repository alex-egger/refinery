//! One-word span constructors for the palette in [`super::theme`].
//!
//! Every card in the terminal UI is a handful of spans in palette colours. Written out, each one
//! is `Span::styled(text, Style::default().fg(TEXT_DIM))` — three tokens of noise for one word of
//! meaning, repeated a few hundred times. Here the meaning is the name: a span says what it is
//! for, and the colour follows from that.
//!
//! The palette still owns the colours; this module only names them, and the table below is the
//! whole vocabulary. Every colour gets three forms — plain, `_bold`, `_italic` — so a card never
//! has to fall back to `Span::styled` for want of a name. The forms nobody has reached for yet
//! are allowed to sit here: a vocabulary that is complete is predictable, and the test the table
//! generates keeps every one of them tied to the exact `Span::styled` call it stands for.

use std::borrow::Cow;

use ratatui::{
	style::{Modifier, Style},
	text::Span,
};

use super::theme::{
	ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, BRAND_VIOLET, DRAWER_BORDER,
	TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED, TOOL_GOLD,
};

/// Generate the vocabulary from one table, and with it the test that pins it to the palette.
macro_rules! vocabulary {
	($($(#[$doc:meta])* $plain:ident / $bold:ident / $italic:ident => $colour:ident,)*) => {
		$(
			$(#[$doc])*
			#[allow(dead_code, reason = "a complete vocabulary: not every form is reached for yet")]
			pub(crate) fn $plain<'a>(text: impl Into<Cow<'a, str>>) -> Span<'a> {
				Span::styled(text, Style::default().fg($colour))
			}

			#[allow(dead_code, reason = "a complete vocabulary: not every form is reached for yet")]
			pub(crate) fn $bold<'a>(text: impl Into<Cow<'a, str>>) -> Span<'a> {
				Span::styled(
					text,
					Style::default().fg($colour).add_modifier(Modifier::BOLD),
				)
			}

			#[allow(dead_code, reason = "a complete vocabulary: not every form is reached for yet")]
			pub(crate) fn $italic<'a>(text: impl Into<Cow<'a, str>>) -> Span<'a> {
				Span::styled(
					text,
					Style::default().fg($colour).add_modifier(Modifier::ITALIC),
				)
			}
		)*

		#[cfg(test)]
		mod tests {
			use super::*;
			use ratatui::{
				style::{Modifier, Style},
				text::Span,
			};

			/// Every name is the exact `Span::styled` call it replaces, so the vocabulary cannot
			/// drift away from the palette it names.
			#[test]
			fn every_name_is_the_span_it_stands_for() {
				$(
					let made = $plain("x");
					let want = Span::styled("x", Style::default().fg($colour));
					assert_eq!(made.style, want.style, stringify!($plain));
					assert_eq!(made.content, want.content, stringify!($plain));

					let made = $bold("x");
					let want = Span::styled(
						"x",
						Style::default().fg($colour).add_modifier(Modifier::BOLD),
					);
					assert_eq!(made.style, want.style, stringify!($bold));
					assert_eq!(made.content, want.content, stringify!($bold));

					let made = $italic("x");
					let want = Span::styled(
						"x",
						Style::default().fg($colour).add_modifier(Modifier::ITALIC),
					);
					assert_eq!(made.style, want.style, stringify!($italic));
					assert_eq!(made.content, want.content, stringify!($italic));
				)*
			}
		}
	};
}

vocabulary! {
	/// Quiet secondary text: a label, a count, a hint.
	dim / dim_bold / dim_italic => TEXT_DIM,
	/// The text a card is mostly made of.
	body / body_bold / body_italic => TEXT_BODY,
	/// Quieter than body: a caption, the state of something.
	muted / muted_bold / muted_italic => TEXT_MUTED,
	/// The accent: what is live, selected, or named as the subject.
	accent / accent_bold / accent_italic => BRAND_CYAN,
	/// Success.
	ok / ok_bold / ok_italic => ACCENT_OK,
	/// Caution.
	warn / warn_bold / warn_italic => ACCENT_WARN,
	/// Failure.
	err / err_bold / err_italic => ACCENT_ERR,
	/// The brightest neutral: the one thing on the card that matters most.
	bright / bright_bold / bright_italic => TEXT_BRIGHT,
	/// The agent's actions: the tool calls it makes.
	gold / gold_bold / gold_italic => TOOL_GOLD,
	/// `:command` mode, and nothing else.
	violet / violet_bold / violet_italic => BRAND_VIOLET,
	/// A rule or a frame.
	border / border_bold / border_italic => BORDER_DIM,
	/// The drawer's frame.
	drawer / drawer_bold / drawer_italic => DRAWER_BORDER,
}
