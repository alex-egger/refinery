//! The register of risks, and the decision points that would reopen the decision.

use super::Store;
use crate::now;

impl Store {
	/// Keep one line of the register, with its likelihood, its impact and its mitigation.
	pub fn decide_add_risk<'a>(
		&'a self,
		decision: i64,
		text: &'a str,
		likelihood: &'a str,
		impact: &'a str,
		mitigation: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<()>> {
		std::boxed::Box::pin(
			self.decide_add_risk_chain(decision, text, likelihood, impact, mitigation),
		)
	}

	async fn decide_add_risk_chain(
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
	pub fn decide_add_point<'a>(
		&'a self,
		decision: i64,
		trigger: &'a str,
		options: &'a [String],
		watch: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<()>> {
		std::boxed::Box::pin(self.decide_add_point_chain(decision, trigger, options, watch))
	}

	async fn decide_add_point_chain(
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
