//! User-configurable execution budgets, turn ceilings, and the process-wide live config state.

use std::future::Future;
use std::sync::{Arc, LazyLock, RwLock, atomic::AtomicU64};

use serde::{Deserialize, Serialize};

tokio::task_local! {
	/// Explicitly propagated interactive-session ledger. No task local falls back to the legacy
	/// process-wide ledger, preserving non-TUI embedders and existing tests.
	static ACTIVE_BUDGET: Arc<SharedBudget>;
}

/// Default maximum tool-calling turns per orchestrator prompt before graceful synthesis.
pub const DEFAULT_ORCHESTRATOR_MAX_TURNS: usize = 300;
/// Upper bound on configurable orchestrator tool-calling turns per prompt.
pub const MAX_ORCHESTRATOR_TURNS_CEILING: usize = 2_000;

/// Default maximum tool-calling turns per delegated subagent before graceful synthesis.
pub const DEFAULT_SUBAGENT_MAX_TURNS: usize = 120;
/// Upper bound on configurable subagent tool-calling turns per task.
pub const MAX_SUBAGENT_TURNS_CEILING: usize = 1_000;

/// Underlying `rig` engine step cap (+headroom above [`MAX_ORCHESTRATOR_TURNS_CEILING`] so
/// live `/budget` updates take effect immediately without rebuilding the [`rig::Agent`]).
pub const ENGINE_HARD_MAX_TURNS: usize = MAX_ORCHESTRATOR_TURNS_CEILING + 8;

/// User-configurable execution budget governing turn counts, token volume, and USD spend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetConfig {
	/// Maximum tool-calling turns per orchestrator prompt before final synthesis (default: 300).
	pub max_turns: usize,
	/// Default maximum tool-calling turns per delegated subagent (default: 120).
	pub subagent_max_turns: usize,
	/// Optional default token ceiling per delegated subagent; explicit task limits take precedence.
	pub subagent_max_tokens: Option<u64>,
	/// Optional default USD ceiling per delegated subagent; explicit task limits take precedence.
	pub subagent_max_cost_usd: Option<f64>,
	/// Optional token ceiling per turn/run before graceful synthesis triggers.
	pub max_turn_tokens: Option<u64>,
	/// Optional USD spend ceiling per turn/run before graceful synthesis triggers.
	pub max_turn_cost_usd: Option<f64>,
	/// Optional cumulative session USD spend ceiling across orchestrator and subagents.
	pub max_session_cost_usd: Option<f64>,
	/// When `true` (default), reaching a budget ceiling strips advertised tools for one
	/// final synthesis step instead of aborting the run with `MaxTurns` error.
	pub soft_landing: bool,
}

impl Default for BudgetConfig {
	fn default() -> Self {
		Self {
			max_turns: DEFAULT_ORCHESTRATOR_MAX_TURNS,
			subagent_max_turns: DEFAULT_SUBAGENT_MAX_TURNS,
			subagent_max_tokens: None,
			subagent_max_cost_usd: None,
			max_turn_tokens: None,
			max_turn_cost_usd: None,
			max_session_cost_usd: None,
			soft_landing: true,
		}
	}
}

impl BudgetConfig {
	/// Clamp turn counts into valid bounds and normalize zero/negative caps to `None`.
	pub fn sanitized(mut self) -> Self {
		self.max_turns = self.max_turns.clamp(1, MAX_ORCHESTRATOR_TURNS_CEILING);
		self.subagent_max_turns = self.subagent_max_turns.clamp(1, MAX_SUBAGENT_TURNS_CEILING);
		if self.max_turn_tokens == Some(0) {
			self.max_turn_tokens = None;
		}
		if self.subagent_max_tokens == Some(0) {
			self.subagent_max_tokens = None;
		}
		if self
			.subagent_max_cost_usd
			.is_some_and(|v| !v.is_finite() || v <= 0.0)
		{
			self.subagent_max_cost_usd = None;
		}
		if self
			.max_turn_cost_usd
			.is_some_and(|v| !v.is_finite() || v <= 0.0)
		{
			self.max_turn_cost_usd = None;
		}
		if self
			.max_session_cost_usd
			.is_some_and(|v| !v.is_finite() || v <= 0.0)
		{
			self.max_session_cost_usd = None;
		}
		self
	}

	/// Resolve an explicit subagent `max_turns` override against [`Self::subagent_max_turns`].
	pub fn resolve_subagent_turns(&self, requested: Option<usize>) -> usize {
		requested
			.unwrap_or(self.subagent_max_turns)
			.clamp(1, MAX_SUBAGENT_TURNS_CEILING)
	}
}

/// Thread-safe shared budget state and cumulative session spend ledger.
#[derive(Debug)]
pub struct SharedBudget {
	pub(super) config: RwLock<BudgetConfig>,
	pub session_cost_bits: AtomicU64,
	pub session_tokens: AtomicU64,
	/// Model calls of this session whose cost the provider never reported. The dollar total
	/// leaves them out, so whoever prints the total says how many it is missing.
	pub session_unpriced: AtomicU64,
	pub last_exhausted_note: RwLock<Option<String>>,
	/// The one sentence a run says about its unpriced calls, set once and shown where the
	/// budget notice is shown.
	pub unpriced_notice: RwLock<Option<String>>,
	pub(super) effective_active_tools: RwLock<Option<Vec<String>>>,
}

impl Default for SharedBudget {
	fn default() -> Self {
		Self::new(BudgetConfig::default())
	}
}

impl SharedBudget {
	pub fn new(config: BudgetConfig) -> Self {
		Self {
			config: RwLock::new(config.sanitized()),
			session_cost_bits: AtomicU64::new(0.0_f64.to_bits()),
			session_tokens: AtomicU64::new(0),
			session_unpriced: AtomicU64::new(0),
			last_exhausted_note: RwLock::new(None),
			unpriced_notice: RwLock::new(None),
			effective_active_tools: RwLock::new(None),
		}
	}

	pub fn snapshot(&self) -> BudgetConfig {
		self.config.read().map(|g| g.clone()).unwrap_or_default()
	}
	pub fn set_effective_active_tools(&self, tools: Vec<String>) {
		if let Ok(mut guard) = self.effective_active_tools.write() {
			*guard = Some(tools);
		}
	}

	pub fn effective_active_tools(&self) -> Option<Vec<String>> {
		self.effective_active_tools
			.read()
			.ok()
			.and_then(|g| g.clone())
	}

	pub fn replace_config(&self, config: BudgetConfig) {
		if let Ok(mut g) = self.config.write() {
			*g = config.sanitized();
		}
	}

	pub fn update<F, R>(&self, f: F) -> R
	where
		F: FnOnce(&mut BudgetConfig) -> R,
	{
		let mut guard = self
			.config
			.write()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		let out = f(&mut guard);
		*guard = guard.clone().sanitized();
		out
	}
}

/// Process-wide live execution budget shared between the orchestrator TUI and subagent pool.
pub static GLOBAL_BUDGET: LazyLock<Arc<SharedBudget>> =
	LazyLock::new(|| Arc::new(SharedBudget::default()));

/// Return the current interactive tab's ledger, or the process-wide ledger outside a tab scope.
pub fn active_budget() -> Arc<SharedBudget> {
	ACTIVE_BUDGET
		.try_with(Clone::clone)
		.unwrap_or_else(|_| GLOBAL_BUDGET.clone())
}

/// Run a future with an explicit interactive-session budget ledger.
pub async fn with_session_budget<F: Future>(
	budget: Arc<SharedBudget>,
	future: F,
) -> F::Output {
	ACTIVE_BUDGET.scope(budget, future).await
}

/// Synchronous counterpart used at turn/poll and draw boundaries.
pub fn with_session_budget_sync<R>(budget: Arc<SharedBudget>, f: impl FnOnce() -> R) -> R {
	ACTIVE_BUDGET.sync_scope(budget, f)
}
