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
pub(crate) use self::{
	control::{convoy_supervisor_status, pause_convoy},
	scheduler::resume_convoy,
};

#[cfg(test)]
mod tests;
