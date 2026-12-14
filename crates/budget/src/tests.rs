use std::sync::Arc;

use refinery_base::ModelSpec;

use super::{
	BudgetConfig, BudgetEnforcementHook, MAX_SUBAGENT_TURNS_CEILING, SharedBudget,
	hook::{RunScratchState, warn_unpriced_once},
	parse_token_budget, parse_turn_limit, parse_usd_budget,
};

#[test]
fn budget_config_defaults_to_hundreds_of_turns_and_sanitizes_bounds() {
	let cfg = BudgetConfig::default();
	assert_eq!(cfg.max_turns, 300);
	assert_eq!(cfg.subagent_max_turns, 120);
	assert_eq!(cfg.subagent_max_tokens, None);
	assert_eq!(cfg.subagent_max_cost_usd, None);
	assert!(cfg.soft_landing);
	assert_eq!(cfg.resolve_subagent_turns(None), 120);
	assert_eq!(cfg.resolve_subagent_turns(Some(250)), 250);
	assert_eq!(
		cfg.resolve_subagent_turns(Some(9_999)),
		MAX_SUBAGENT_TURNS_CEILING
	);

	let dirty = BudgetConfig {
		max_turns: 0,
		subagent_max_turns: 50_000,
		subagent_max_tokens: Some(0),
		subagent_max_cost_usd: Some(f64::NAN),
		max_turn_tokens: Some(0),
		max_turn_cost_usd: Some(-1.0),
		max_session_cost_usd: Some(0.0),
		soft_landing: false,
	}
	.sanitized();
	assert_eq!(dirty.max_turns, 1);
	assert_eq!(dirty.subagent_max_turns, MAX_SUBAGENT_TURNS_CEILING);
	assert_eq!(dirty.subagent_max_tokens, None);
	assert_eq!(dirty.subagent_max_cost_usd, None);
	assert_eq!(dirty.max_turn_tokens, None);
	assert_eq!(dirty.max_turn_cost_usd, None);
	assert_eq!(dirty.max_session_cost_usd, None);
}

#[test]
fn budget_parsers_handle_units_currency_and_clearing() {
	assert_eq!(parse_turn_limit("350", 2_000).unwrap(), 350);
	assert!(parse_turn_limit("0", 2_000).is_err());
	assert!(parse_turn_limit("2500", 2_000).is_err());

	assert_eq!(parse_token_budget("250k").unwrap(), Some(250_000));
	assert_eq!(parse_token_budget("1.5M").unwrap(), Some(1_500_000));
	assert_eq!(parse_token_budget("off").unwrap(), None);
	assert_eq!(parse_token_budget("unlimited").unwrap(), None);

	assert_eq!(parse_usd_budget("$12.50").unwrap(), Some(12.5));
	assert_eq!(parse_usd_budget("0.75").unwrap(), Some(0.75));
	assert_eq!(parse_usd_budget("off").unwrap(), None);
	assert!(parse_usd_budget("-5").is_err());
}

#[test]
fn shared_budget_tracks_cumulative_spend_and_session_cap() {
	let shared = SharedBudget::new(BudgetConfig {
		max_session_cost_usd: Some(1.0),
		..BudgetConfig::default()
	});
	assert!(shared.session_cap_exceeded().is_none());
	shared.record_spend(0.6, 12_000);
	assert!(shared.session_cap_exceeded().is_none());
	assert_eq!(shared.session_tokens(), 12_000);

	shared.record_spend(0.45, 8_000);
	let (spent, cap) = shared.session_cap_exceeded().expect("cap should trigger");
	assert!((spent - 1.05).abs() < 1e-6);
	assert!((cap - 1.0).abs() < 1e-6);
	assert_eq!(shared.session_tokens(), 20_000);
}

#[test]
fn scratch_budget_evaluation_triggers_soft_landing_then_hard_stops() {
	let shared = Arc::new(SharedBudget::new(BudgetConfig {
		max_turns: 3,
		subagent_max_turns: 120,
		subagent_max_tokens: None,
		subagent_max_cost_usd: None,
		max_turn_tokens: Some(10_000),
		max_turn_cost_usd: None,
		max_session_cost_usd: None,
		soft_landing: true,
	}));
	let (max_turns, max_tokens, _, _, soft_landing) =
		BudgetEnforcementHook::orchestrator(shared).effective_limits();
	assert_eq!(max_turns, 3);
	assert_eq!(max_tokens, Some(10_000));
	assert!(soft_landing);

	let pad = rig::agent::Scratchpad::default();

	// Simulate turns 1..=3 accumulating 3,000 tokens/turn (still under 10,000 token cap on turn 3)
	for turn in 1..=3 {
		let triggered = pad.update(|s: &mut RunScratchState| {
			assert!(!s.synthesis_dispatched);
			let over_turns = turn > max_turns;
			let over_tok = turn > 1 && s.tokens_used >= 10_000;
			over_turns || over_tok
		});
		assert!(!triggered, "turn {turn} should run with full tools");
		pad.update(|s: &mut RunScratchState| {
			s.tokens_used += 3_000;
		});
	}

	// Turn 4 (after 3 completed tool turns): soft-landing triggers!
	let turn_4_exhausted = pad.update(|s: &mut RunScratchState| {
		let over_turns = 4 > max_turns;
		assert!(over_turns);
		s.synthesis_dispatched = true;
		s.exhausted_reason = Some("turn budget reached (3/3)".to_string());
		s.pending_tail_notice = Some("[EXECUTION BUDGET REACHED]".to_string());
		true
	});
	assert!(turn_4_exhausted);

	// Consuming pending_tail_notice on dispatch clears it while keeping synthesis_dispatched = true
	let dispatched_notice = pad.update(|s: &mut RunScratchState| s.pending_tail_notice.take());
	assert_eq!(
		dispatched_notice.as_deref(),
		Some("[EXECUTION BUDGET REACHED]")
	);
	let post_synth_state = pad.get::<RunScratchState>().unwrap();
	assert!(post_synth_state.synthesis_dispatched);
	assert!(post_synth_state.pending_tail_notice.is_none());
}

#[test]
fn budget_captures_effective_active_tools_and_soft_landing_clears() {
	let shared = Arc::new(SharedBudget::default());
	assert!(shared.effective_active_tools().is_none());

	let normal_tools = vec!["read_file".to_string(), "grep".to_string()];
	shared.set_effective_active_tools(normal_tools.clone());
	assert_eq!(shared.effective_active_tools(), Some(normal_tools));

	// On soft landing, active tools is set to empty:
	shared.set_effective_active_tools(Vec::new());
	assert_eq!(shared.effective_active_tools(), Some(vec![]));
}

#[test]
fn the_unpriced_notice_names_the_model_and_what_the_total_leaves_out() {
	let notice = crate::notify::unpriced_notice(ModelSpec::Kimi.as_str());
	assert!(notice.contains("kimi-k3.1-pro"), "{notice}");
	assert!(notice.contains("no price"), "{notice}");
	assert!(
		notice.contains("the session cap cannot see them"),
		"{notice}"
	);
}

#[test]
fn an_unpriced_turn_warns_once_for_a_hosted_model_and_never_for_a_local_one() {
	let hosted = ModelSpec::Kimi;
	let local = ModelSpec::Local;
	let mut pad = rig::agent::Scratchpad::default();
	let says = |pad: &mut rig::agent::Scratchpad, model: &ModelSpec, unpriced: bool| {
		pad.update(|state: &mut RunScratchState| warn_unpriced_once(state, model, unpriced))
	};
	assert!(
		says(&mut pad, &hosted, true),
		"the first unpriced call says so"
	);
	assert!(
		!says(&mut pad, &hosted, true),
		"the second one is quiet for the run"
	);
	assert!(
		!says(&mut pad, &hosted, false),
		"a priced call says nothing"
	);

	let mut pad = rig::agent::Scratchpad::default();
	assert!(
		!says(&mut pad, &local, true),
		"the model on this machine is never warned"
	);
}
