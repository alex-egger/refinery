//! Session-keyed, one-shot human approval for what a model does to a workspace.
//!
//! A `shell` command asks here from inside the tool. Every other tool a root session calls asks
//! here from [`crate::permissions::PermissionHook`] before it runs. Either way nothing proceeds until the user
//! answers. The TUI subscribes at startup, shows each request above the input box, and resolves it
//! with the user's answer. Nothing else may grant one: with no listener, in a headless run or a
//! subagent, every request fails and the caller refuses.

use std::{
	collections::HashMap,
	sync::{Arc, LazyLock, Mutex, MutexGuard},
	time::Instant,
};

use tokio::sync::{broadcast, oneshot};

use super::permissions::PermissionClass;
use refinery_base::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
	pub id: u64,
	pub session_id: u64,
	pub subject: ApprovalSubject,
	/// When the call started waiting, so the screen can say for how long.
	pub since: Instant,
}

/// What is asking: a shell command, or another tool by what it is about to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalSubject {
	Shell {
		command: String,
		cwd: String,
		timeout_secs: u64,
	},
	Tool {
		name: String,
		class: PermissionClass,
		summary: String,
	},
}

impl ApprovalRequest {
	/// The tool behind the request.
	pub fn tool_name(&self) -> &str {
		match &self.subject {
			ApprovalSubject::Shell { .. } => "shell",
			ApprovalSubject::Tool { name, .. } => name,
		}
	}

	/// Whether "always" is an answer. A shell command is arbitrary, so it asks every time.
	pub fn remembers(&self) -> bool {
		matches!(self.subject, ApprovalSubject::Tool { .. })
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
	Approved,
	/// Approved, and the tool behind the request goes unasked for the rest of the run.
	ApprovedAlways,
	Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalEvent {
	Requested(ApprovalRequest),
	Resolved { request_id: u64, session_id: u64 },
}

/// Whether a request is the call the user read on the prompt: the same tool, and the same
/// arguments as shown. The summary line is what the answer stood on, so it is what an "always"
/// is matched against. Only a tool can match: a shell command is arbitrary and asks every time.
fn is_the_same_call(request: &ApprovalRequest, tool: &str, about: &str) -> bool {
	matches!(
		&request.subject,
		ApprovalSubject::Tool { name, summary, .. } if name == tool && summary == about
	)
}

#[derive(Debug)]
pub struct ApprovalResolution {
	pub(crate) decision: ApprovalDecision,
	pub(crate) reason: Option<String>,
}

struct Pending {
	request: ApprovalRequest,
	tx: oneshot::Sender<ApprovalResolution>,
}

#[derive(Default)]
struct State {
	next_id: u64,
	listener_available: bool,
	pending: HashMap<(u64, u64), Pending>,
}

struct Inner {
	state: Mutex<State>,
	tx: broadcast::Sender<ApprovalEvent>,
}

impl Inner {
	fn lock(&self) -> MutexGuard<'_, State> {
		self.state.lock().unwrap_or_else(|error| error.into_inner())
	}

	fn resolved(&self, session_id: u64, request_id: u64) {
		let _ = self.tx.send(ApprovalEvent::Resolved {
			request_id,
			session_id,
		});
	}

	fn settle(
		&self,
		pending: Pending,
		decision: ApprovalDecision,
		reason: Option<String>,
	) -> Result<ApprovalRequest, Error> {
		pending
			.tx
			.send(ApprovalResolution { decision, reason })
			.map_err(|_| {
				format!(
					"approval #{} for session {} was cancelled before resolution",
					pending.request.id, pending.request.session_id
				)
			})?;
		let request = pending.request;
		self.resolved(request.session_id, request.id);
		Ok(request)
	}

	fn resolve(
		&self,
		session_id: u64,
		request_id: u64,
		decision: ApprovalDecision,
		reason: Option<String>,
	) -> Result<ApprovalRequest, Error> {
		let pending = self
			.lock()
			.pending
			.remove(&(session_id, request_id))
			.ok_or_else(|| {
				format!("approval #{request_id} for session {session_id} is stale or unknown")
			})?;
		self.settle(pending, decision, reason)
	}

	/// Answer every pending request that is the same call the user answered, and say how many.
	/// A call of the same tool with other arguments is a call nobody saw in that shape, so it
	/// keeps waiting for its own answer.
	fn approve_tool(&self, tool: &str, about: &str) -> usize {
		let pending: Vec<Pending> = {
			let mut state = self.lock();
			let keys: Vec<(u64, u64)> = state
				.pending
				.iter()
				.filter(|(_, entry)| is_the_same_call(&entry.request, tool, about))
				.map(|(key, _)| *key)
				.collect();
			keys.into_iter()
				.filter_map(|key| state.pending.remove(&key))
				.collect()
		};
		pending.into_iter().fold(0, |ran, entry| {
			usize::from(self.settle(entry, ApprovalDecision::Approved, None).is_ok()) + ran
		})
	}

	fn deny_session(&self, session_id: u64, reason: &str) -> usize {
		let ids: Vec<u64> = self
			.lock()
			.pending
			.keys()
			.filter(|(session, _)| *session == session_id)
			.map(|(_, id)| *id)
			.collect();
		let mut denied = 0;
		for id in ids {
			if self
				.resolve(
					session_id,
					id,
					ApprovalDecision::Denied,
					Some(reason.to_string()),
				)
				.is_ok()
			{
				denied += 1;
			}
		}
		denied
	}
}

#[derive(Clone)]
struct Broker {
	inner: Arc<Inner>,
}

impl Broker {
	fn new() -> Self {
		let (tx, _) = broadcast::channel(64);
		Self {
			inner: Arc::new(Inner {
				state: Mutex::new(State {
					next_id: 1,
					..State::default()
				}),
				tx,
			}),
		}
	}

	fn subscribe(&self) -> broadcast::Receiver<ApprovalEvent> {
		self.inner.tx.subscribe()
	}

	fn set_listener(&self, available: bool) {
		let sessions: Vec<u64> = {
			let mut state = self.inner.lock();
			state.listener_available = available;
			if available {
				Vec::new()
			} else {
				state.pending.keys().map(|(session, _)| *session).collect()
			}
		};
		if !available {
			for session in sessions {
				self.inner
					.deny_session(session, "HITL approval listener closed");
			}
		}
	}

	fn request(
		&self,
		session_id: u64,
		subject: ApprovalSubject,
	) -> Result<ApprovalWait, Error> {
		let (tx, rx) = oneshot::channel();
		let request = {
			let mut state = self.inner.lock();
			if !state.listener_available {
				return Err("no HITL approval listener; nothing was run".into());
			}
			let id = state.next_id.max(1);
			state.next_id = id.wrapping_add(1).max(1);
			let request = ApprovalRequest {
				id,
				session_id,
				subject,
				since: Instant::now(),
			};
			state.pending.insert(
				(session_id, id),
				Pending {
					request: request.clone(),
					tx,
				},
			);
			request
		};
		if self
			.inner
			.tx
			.send(ApprovalEvent::Requested(request.clone()))
			.is_err()
		{
			self.inner.lock().pending.remove(&(session_id, request.id));
			return Err("no HITL approval subscriber; nothing was run".into());
		}
		Ok(ApprovalWait {
			inner: Arc::clone(&self.inner),
			session_id,
			id: request.id,
			rx: Some(rx),
			settled: false,
		})
	}

	fn pending(&self) -> Vec<ApprovalRequest> {
		let mut pending: Vec<_> = self
			.inner
			.lock()
			.pending
			.values()
			.map(|entry| entry.request.clone())
			.collect();
		pending.sort_by_key(|request| (request.session_id, request.id));
		pending
	}
}

static GLOBAL: LazyLock<Broker> = LazyLock::new(Broker::new);

pub fn subscribe_approvals() -> broadcast::Receiver<ApprovalEvent> {
	GLOBAL.subscribe()
}

pub fn set_approval_listener(available: bool) {
	GLOBAL.set_listener(available);
}

pub fn pending_approvals() -> Vec<ApprovalRequest> {
	GLOBAL.pending()
}

pub fn resolve_approval(
	session_id: u64,
	request_id: u64,
	decision: ApprovalDecision,
) -> Result<ApprovalRequest, Error> {
	GLOBAL.inner.resolve(session_id, request_id, decision, None)
}

/// Run every request still waiting that is the same call as the one the user answered "always"
/// for: the same tool, and the same arguments as the user saw them. A call of the same tool with
/// other arguments keeps waiting for its own answer; the tool itself is allowed for the rest of
/// the run by the rule the answer wrote.
pub fn approve_tool_requests(tool: &str, about: &str) -> usize {
	GLOBAL.inner.approve_tool(tool, about)
}

pub struct ApprovalWait {
	inner: Arc<Inner>,
	session_id: u64,
	id: u64,
	rx: Option<oneshot::Receiver<ApprovalResolution>>,
	settled: bool,
}

impl ApprovalWait {
	pub async fn wait(mut self) -> Result<ApprovalResolution, Error> {
		let rx = self
			.rx
			.take()
			.ok_or_else(|| "approval wait already consumed".to_string())?;
		let resolution = rx
			.await
			.map_err(|_| "approval response channel closed".to_string())?;
		self.settled = true;
		Ok(resolution)
	}
}

impl Drop for ApprovalWait {
	fn drop(&mut self) {
		if self.settled {
			return;
		}
		let pending = self
			.inner
			.lock()
			.pending
			.remove(&(self.session_id, self.id));
		if let Some(pending) = pending {
			let _ = self.inner.settle(
				pending,
				ApprovalDecision::Denied,
				Some("approval wait cancelled".into()),
			);
		}
	}
}

pub fn request_shell_approval(
	session_id: u64,
	command: String,
	cwd: String,
	timeout_secs: u64,
) -> Result<ApprovalWait, Error> {
	GLOBAL.request(
		session_id,
		ApprovalSubject::Shell {
			command,
			cwd,
			timeout_secs,
		},
	)
}

pub fn request_tool_approval(
	session_id: u64,
	name: &str,
	class: PermissionClass,
	summary: String,
) -> Result<ApprovalWait, Error> {
	GLOBAL.request(
		session_id,
		ApprovalSubject::Tool {
			name: name.to_string(),
			class,
			summary,
		},
	)
}

#[cfg(test)]
mod tests;
