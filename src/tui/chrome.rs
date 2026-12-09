//! Input box borders, queued-prompt rows, and the single status line under the input box.

mod approval;
mod composer;
mod status;
mod tabs;

pub(crate) use approval::build_approval_lines;
pub(crate) use composer::{
	build_composer_bottom_border, build_composer_top_border, build_queued_prompt_lines,
	composer_border_color, frame_composer_line,
};
pub(crate) use status::{build_status_line, clip_spans, mode_hints};
pub(crate) use tabs::{TabLine, build_tab_line};
