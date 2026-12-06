//! The register of risks, and the decision points that would reopen the decision.

use super::Store;
use crate::loop_v1::memory::now;

impl Store {
	/// Keep one line of the register, with its likelihood, its impact and its mitigation.
	pub(crate) async fn decide_add_risk(
		&self,
		decision: i64,
		text: &str,
		likelihood: &str,
		impact: &str,
		mitigation: &str,
	) -> sqlx::Result<()> {
		sqlx::query!(
			r#"
            INSERT INTO decision_risks (decision_id, text, likelihood, impact, mitigation,
                                        added_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
			decision,
			text,
			likelihood,
			impact,
			mitigation,
			now()
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// Keep what would reopen the decision, the options it would then hold, and the watch the
	/// point became when a query can be run for it. The options are kept one a line.
	pub(crate) async fn decide_add_point(
		&self,
		decision: i64,
		trigger: &str,
		options: &[String],
		watch: &str,
	) -> sqlx::Result<()> {
		sqlx::query!(
			r#"
            INSERT INTO decision_points (decision_id, trigger_text, options, watch, added_at)
            VALUES (?1, ?2, ?3, ?4, ?5)
            "#,
			decision,
			trigger,
			options.join("\n"),
			watch,
			now()
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}
}
