//! Supervised background Convoy dispatch and Git-native worker completion lifecycle.

mod completion;
mod control;
mod dispatch;
mod refinery;
mod retry;
mod scheduler;

pub(crate) use self::{
	completion::finish_delegated_worker, dispatch::dispatch_ready_wave,
	refinery::run_convoy_refinery,
};
#[allow(unused_imports)] // Public crate seam for the next control-plane wave.
pub(crate) use self::{
	control::{ConvoySupervisorState, convoy_supervisor_status, pause_convoy},
	scheduler::resume_convoy,
};

#[cfg(test)]
mod tests;
