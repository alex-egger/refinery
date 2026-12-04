//! Session-keyed, one-shot human approval for what a model does to a workspace.
//!
//! A `shell` command asks here from inside the tool. Every other tool a root session calls asks
//! here from [`super::PermissionHook`] before it runs. Either way nothing proceeds until the user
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApprovalRequest {
	pub(crate) id: u64,
	pub(crate) session_id: u64,
	pub(crate) subject: ApprovalSubject,
	/// When the call started waiting, so the screen can say for how long.
	pub(crate) since: Instant,
}

/// What is asking: a shell command, or another tool by what it is about to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApprovalSubject {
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
	pub(crate) fn tool_name(&self) -> &str {
		match &self.subject {
			ApprovalSubject::Shell { .. } => "shell",
			ApprovalSubject::Tool { name, .. } => name,
		}
	}

	/// Whether "always" is an answer. A shell command is arbitrary, so it asks every time.
	pub(crate) fn remembers(&self) -> bool {
		matches!(self.subject, ApprovalSubject::Tool { .. })
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApprovalDecision {
	Approved,
	/// Approved, and the tool behind the request goes unasked for the rest of the run.
	ApprovedAlways,
	Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApprovalEvent {
	Requested(ApprovalRequest),
	Resolved { request_id: u64, session_id: u64 },
}

#[derive(Debug)]
pub(crate) struct ApprovalResolution {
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
	) -> Result<ApprovalRequest, String> {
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
	) -> Result<ApprovalRequest, String> {
		let pending = self
			.lock()
			.pending
			.remove(&(session_id, request_id))
			.ok_or_else(|| {
				format!("approval #{request_id} for session {session_id} is stale or unknown")
			})?;
		self.settle(pending, decision, reason)
	}

	/// Answer every pending request whose tool is `tool`, and say how many.
	fn approve_tool(&self, tool: &str) -> usize {
		let pending: Vec<Pending> = {
			let mut state = self.lock();
			let keys: Vec<(u64, u64)> = state
				.pending
				.iter()
				.filter(|(_, entry)| entry.request.tool_name() == tool)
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
	) -> Result<ApprovalWait, String> {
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

pub(crate) fn subscribe_approvals() -> broadcast::Receiver<ApprovalEvent> {
	GLOBAL.subscribe()
}

pub(crate) fn set_approval_listener(available: bool) {
	GLOBAL.set_listener(available);
}

pub(crate) fn pending_approvals() -> Vec<ApprovalRequest> {
	GLOBAL.pending()
}

pub(crate) fn resolve_approval(
	session_id: u64,
	request_id: u64,
	decision: ApprovalDecision,
) -> Result<ApprovalRequest, String> {
	GLOBAL.inner.resolve(session_id, request_id, decision, None)
}

/// Run every request still waiting on `tool`. Called once the user has said "always" for it, so
/// the same call queued behind it on another tab does not ask again.
pub(crate) fn approve_tool_requests(tool: &str) -> usize {
	GLOBAL.inner.approve_tool(tool)
}

/// Refuse every request a session is still waiting on. Dropping a turn does this by itself, so
/// the TUI has no call for it; it is here for a host that closes a session without its turn.
#[allow(
	dead_code,
	reason = "no caller once a dropped turn refuses its own request"
)]
pub(crate) fn deny_approvals_for_session(session_id: u64, reason: &str) -> usize {
	GLOBAL.inner.deny_session(session_id, reason)
}

pub(crate) struct ApprovalWait {
	inner: Arc<Inner>,
	session_id: u64,
	id: u64,
	rx: Option<oneshot::Receiver<ApprovalResolution>>,
	settled: bool,
}

impl ApprovalWait {
	pub(crate) async fn wait(mut self) -> Result<ApprovalResolution, String> {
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

pub(crate) fn request_shell_approval(
	session_id: u64,
	command: String,
	cwd: String,
	timeout_secs: u64,
) -> Result<ApprovalWait, String> {
	GLOBAL.request(
		session_id,
		ApprovalSubject::Shell {
			command,
			cwd,
			timeout_secs,
		},
	)
}

pub(crate) fn request_tool_approval(
	session_id: u64,
	name: &str,
	class: PermissionClass,
	summary: String,
) -> Result<ApprovalWait, String> {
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
mod tests {
	use super::*;

	fn shell(command: &str) -> ApprovalSubject {
		ApprovalSubject::Shell {
			command: command.into(),
			cwd: ".".into(),
			timeout_secs: 10,
		}
	}

	fn tool(name: &str, summary: &str) -> ApprovalSubject {
		ApprovalSubject::Tool {
			name: name.into(),
			class: PermissionClass::Read,
			summary: summary.into(),
		}
	}

	fn request(id: u64, session_id: u64, subject: ApprovalSubject) -> ApprovalRequest {
		ApprovalRequest {
			id,
			session_id,
			subject,
			since: Instant::now(),
		}
	}

	#[test]
	fn listener_and_subscriber_are_both_required() {
		let broker = Broker::new();
		assert!(broker.request(1, shell("true")).is_err());
		broker.set_listener(true);
		assert!(broker.request(1, shell("true")).is_err());
		let _receiver = broker.subscribe();
		assert!(broker.request(1, shell("true")).is_ok());
	}

	#[tokio::test]
	async fn resolution_is_session_scoped_and_one_shot() {
		let broker = Broker::new();
		let _receiver = broker.subscribe();
		broker.set_listener(true);
		let wait = broker.request(7, shell("printf ok")).unwrap();
		let id = broker.pending()[0].id;
		assert!(
			broker
				.inner
				.resolve(8, id, ApprovalDecision::Approved, None)
				.is_err()
		);
		broker
			.inner
			.resolve(7, id, ApprovalDecision::Approved, None)
			.unwrap();
		assert!(
			broker
				.inner
				.resolve(7, id, ApprovalDecision::Denied, None)
				.is_err()
		);
		assert_eq!(
			wait.wait().await.unwrap().decision,
			ApprovalDecision::Approved
		);
	}

	#[test]
	fn dropping_wait_expires_request() {
		let broker = Broker::new();
		let mut receiver = broker.subscribe();
		broker.set_listener(true);
		let wait = broker.request(9, shell("true")).unwrap();
		let id = broker.pending()[0].id;
		drop(wait);
		assert!(broker.pending().is_empty());
		assert!(matches!(
			receiver.try_recv(),
			Ok(ApprovalEvent::Requested(_))
		));
		assert!(matches!(
			receiver.try_recv(),
			Ok(ApprovalEvent::Resolved { request_id, session_id: 9 }) if request_id == id
		));
	}

	#[tokio::test]
	async fn disabling_listener_denies_pending_requests() {
		let broker = Broker::new();
		let _receiver = broker.subscribe();
		broker.set_listener(true);
		let wait = broker.request(10, shell("true")).unwrap();
		broker.set_listener(false);
		let resolution = wait.wait().await.unwrap();
		assert_eq!(resolution.decision, ApprovalDecision::Denied);
		assert!(resolution.reason.unwrap().contains("listener closed"));
	}

	#[tokio::test]
	async fn always_runs_the_rest_of_the_same_tool_and_nothing_else() {
		let broker = Broker::new();
		let _receiver = broker.subscribe();
		broker.set_listener(true);
		let grep_a = broker.request(1, tool("grep", "pattern todo")).unwrap();
		let grep_b = broker.request(2, tool("grep", "pattern fixme")).unwrap();
		let write = broker.request(2, tool("write_file", "path a.rs")).unwrap();
		assert_eq!(broker.pending().len(), 3);

		assert_eq!(broker.inner.approve_tool("grep"), 2);
		let write_id = broker.pending()[0].id;
		assert_eq!(
			broker
				.inner
				.resolve(2, write_id, ApprovalDecision::ApprovedAlways, None)
				.unwrap()
				.subject,
			tool("write_file", "path a.rs")
		);
		assert_eq!(
			write.wait().await.unwrap().decision,
			ApprovalDecision::ApprovedAlways
		);
		assert_eq!(
			grep_a.wait().await.unwrap().decision,
			ApprovalDecision::Approved
		);
		assert_eq!(
			grep_b.wait().await.unwrap().decision,
			ApprovalDecision::Approved
		);
	}

	#[test]
	fn only_a_tool_remembers_an_answer() {
		assert!(!request(0, 1, shell("ls")).remembers());
		assert_eq!(request(0, 1, shell("ls")).tool_name(), "shell");
		let grep = request(0, 1, tool("grep", "pattern todo"));
		assert!(grep.remembers());
		assert_eq!(grep.tool_name(), "grep");
	}
}
