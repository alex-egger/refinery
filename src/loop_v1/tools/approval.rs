//! Session-keyed, one-shot human approval for arbitrary shell commands.
//!
//! The `shell` tool calls `request_shell_approval` and refuses the command when that fails. The
//! TUI subscribes at startup, shows each request above the input box, and resolves it with the
//! user's answer. Nothing else may grant one: with no listener, in a headless run or a subagent,
//! every `shell` call is refused.

use std::{
	collections::HashMap,
	sync::{Arc, LazyLock, Mutex, MutexGuard},
};

use tokio::sync::{broadcast, oneshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellApprovalRequest {
	pub(crate) id: u64,
	pub(crate) session_id: u64,
	pub(crate) command: String,
	pub(crate) cwd: String,
	pub(crate) timeout_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellApprovalDecision {
	Approved,
	Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShellApprovalEvent {
	Requested(ShellApprovalRequest),
	Resolved { request_id: u64, session_id: u64 },
}

#[derive(Debug)]
pub(crate) struct ShellApprovalResolution {
	pub(crate) decision: ShellApprovalDecision,
	pub(crate) reason: Option<String>,
}

struct Pending {
	request: ShellApprovalRequest,
	tx: oneshot::Sender<ShellApprovalResolution>,
}

#[derive(Default)]
struct State {
	next_id: u64,
	listener_available: bool,
	pending: HashMap<(u64, u64), Pending>,
}

struct Inner {
	state: Mutex<State>,
	tx: broadcast::Sender<ShellApprovalEvent>,
}

impl Inner {
	fn lock(&self) -> MutexGuard<'_, State> {
		self.state.lock().unwrap_or_else(|error| error.into_inner())
	}

	fn resolved(&self, session_id: u64, request_id: u64) {
		let _ = self.tx.send(ShellApprovalEvent::Resolved {
			request_id,
			session_id,
		});
	}

	fn resolve(
		&self,
		session_id: u64,
		request_id: u64,
		decision: ShellApprovalDecision,
		reason: Option<String>,
	) -> Result<ShellApprovalRequest, String> {
		let pending = self
			.lock()
			.pending
			.remove(&(session_id, request_id))
			.ok_or_else(|| {
				format!(
					"shell approval #{request_id} for session {session_id} is stale or unknown"
				)
			})?;
		pending
			.tx
			.send(ShellApprovalResolution { decision, reason })
			.map_err(|_| {
				format!("shell approval #{request_id} was cancelled before resolution")
			})?;
		self.resolved(session_id, request_id);
		Ok(pending.request)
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
					ShellApprovalDecision::Denied,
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

	fn subscribe(&self) -> broadcast::Receiver<ShellApprovalEvent> {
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
		command: String,
		cwd: String,
		timeout_secs: u64,
	) -> Result<ShellApprovalWait, String> {
		let (tx, rx) = oneshot::channel();
		let request = {
			let mut state = self.inner.lock();
			if !state.listener_available {
				return Err("no HITL approval listener; command was not executed".into());
			}
			let id = state.next_id.max(1);
			state.next_id = id.wrapping_add(1).max(1);
			let request = ShellApprovalRequest {
				id,
				session_id,
				command,
				cwd,
				timeout_secs,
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
			.send(ShellApprovalEvent::Requested(request.clone()))
			.is_err()
		{
			self.inner.lock().pending.remove(&(session_id, request.id));
			return Err("no HITL approval subscriber; command was not executed".into());
		}
		Ok(ShellApprovalWait {
			inner: Arc::clone(&self.inner),
			session_id,
			id: request.id,
			rx: Some(rx),
			settled: false,
		})
	}

	fn pending(&self) -> Vec<ShellApprovalRequest> {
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

pub(crate) fn subscribe_shell_approvals() -> broadcast::Receiver<ShellApprovalEvent> {
	GLOBAL.subscribe()
}

pub(crate) fn set_shell_approval_listener(available: bool) {
	GLOBAL.set_listener(available);
}

pub(crate) fn pending_shell_approvals() -> Vec<ShellApprovalRequest> {
	GLOBAL.pending()
}

pub(crate) fn resolve_shell_approval(
	session_id: u64,
	request_id: u64,
	decision: ShellApprovalDecision,
) -> Result<ShellApprovalRequest, String> {
	GLOBAL.inner.resolve(session_id, request_id, decision, None)
}

/// Refuse every command a session is still waiting on. Dropping a turn does this by itself, so
/// the TUI has no call for it; it is here for a host that closes a session without its turn.
#[allow(
	dead_code,
	reason = "no caller once a dropped turn refuses its own request"
)]
pub(crate) fn deny_shell_approvals_for_session(session_id: u64, reason: &str) -> usize {
	GLOBAL.inner.deny_session(session_id, reason)
}

pub(crate) struct ShellApprovalWait {
	inner: Arc<Inner>,
	session_id: u64,
	id: u64,
	rx: Option<oneshot::Receiver<ShellApprovalResolution>>,
	settled: bool,
}

impl ShellApprovalWait {
	pub(crate) async fn wait(mut self) -> Result<ShellApprovalResolution, String> {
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

impl Drop for ShellApprovalWait {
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
			let _ = pending.tx.send(ShellApprovalResolution {
				decision: ShellApprovalDecision::Denied,
				reason: Some("approval wait cancelled".into()),
			});
			self.inner.resolved(self.session_id, self.id);
		}
	}
}

pub(crate) fn request_shell_approval(
	session_id: u64,
	command: String,
	cwd: String,
	timeout_secs: u64,
) -> Result<ShellApprovalWait, String> {
	GLOBAL.request(session_id, command, cwd, timeout_secs)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn listener_and_subscriber_are_both_required() {
		let broker = Broker::new();
		assert!(broker.request(1, "true".into(), ".".into(), 10).is_err());
		broker.set_listener(true);
		assert!(broker.request(1, "true".into(), ".".into(), 10).is_err());
		let _receiver = broker.subscribe();
		assert!(broker.request(1, "true".into(), ".".into(), 10).is_ok());
	}

	#[tokio::test]
	async fn resolution_is_session_scoped_and_one_shot() {
		let broker = Broker::new();
		let _receiver = broker.subscribe();
		broker.set_listener(true);
		let wait = broker
			.request(7, "printf ok".into(), ".".into(), 10)
			.unwrap();
		let id = broker.pending()[0].id;
		assert!(
			broker
				.inner
				.resolve(8, id, ShellApprovalDecision::Approved, None)
				.is_err()
		);
		broker
			.inner
			.resolve(7, id, ShellApprovalDecision::Approved, None)
			.unwrap();
		assert!(
			broker
				.inner
				.resolve(7, id, ShellApprovalDecision::Denied, None)
				.is_err()
		);
		assert_eq!(
			wait.wait().await.unwrap().decision,
			ShellApprovalDecision::Approved
		);
	}

	#[test]
	fn dropping_wait_expires_request() {
		let broker = Broker::new();
		let mut receiver = broker.subscribe();
		broker.set_listener(true);
		let wait = broker.request(9, "true".into(), ".".into(), 10).unwrap();
		let id = broker.pending()[0].id;
		drop(wait);
		assert!(broker.pending().is_empty());
		assert!(matches!(
			receiver.try_recv(),
			Ok(ShellApprovalEvent::Requested(_))
		));
		assert!(matches!(
			receiver.try_recv(),
			Ok(ShellApprovalEvent::Resolved { request_id, session_id: 9 }) if request_id == id
		));
	}

	#[tokio::test]
	async fn disabling_listener_denies_pending_commands() {
		let broker = Broker::new();
		let _receiver = broker.subscribe();
		broker.set_listener(true);
		let wait = broker.request(10, "true".into(), ".".into(), 10).unwrap();
		broker.set_listener(false);
		let resolution = wait.wait().await.unwrap();
		assert_eq!(resolution.decision, ShellApprovalDecision::Denied);
		assert!(resolution.reason.unwrap().contains("listener closed"));
	}
}
