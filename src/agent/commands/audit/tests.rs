use super::*;

#[test]
fn the_layers_are_named_and_the_rest_is_the_question() {
	let (layers, asked) = parse("listeners persistence and why is this process here");
	assert_eq!(layers, ["listeners", "persistence"]);
	assert_eq!(asked, "and why is this process here");
	// None named is the standing look.
	let (layers, asked) = parse("is this chrome helper normal");
	assert!(layers.is_empty());
	assert_eq!(asked, "is this chrome helper normal");
	// A layer twice is a layer once, and the case is the file's own.
	let (layers, asked) = parse("TRUST trust listeners");
	assert_eq!(layers, ["trust", "listeners"]);
	assert!(asked.is_empty());
}

#[test]
fn a_job_names_where_it_starts_and_what_it_costs() {
	let job = AuditJob {
		layers: vec!["listeners", "persistence"],
		asked: "after a trip".to_string(),
		hostname: "bench".to_string(),
		date: "2026-12-06".to_string(),
	};
	let prompt = job.question();
	assert!(
		prompt.contains("The layers named are where it starts: listeners, persistence."),
		"{prompt}"
	);
	assert!(prompt.contains("after a trip"), "{prompt}");
	assert!(prompt.contains("Never call the machine clean"), "{prompt}");
	let look = AuditJob {
		layers: Vec::new(),
		asked: String::new(),
		hostname: "bench".to_string(),
		date: "2026-12-06".to_string(),
	};
	assert!(look.question().contains("It is the standing look"));
	let brief = job.brief();
	assert_eq!(brief.limits.max_turns, 40);
	assert_eq!(brief.limits.max_tokens, Some(250_000));
	assert_eq!(brief.limits.max_cost_usd, Some(2.0));
	assert_eq!(brief.label, "audit");
	// The pack is the specialist's own, and it holds the instrument and the escalation.
	assert!(brief.tools.iter().any(|name| name == "host_audit"));
	assert!(brief.tools.iter().any(|name| name == "escalate_blocker"));
	assert!(
		!brief.tools.iter().any(|name| name == "write_file"),
		"the run changes nothing"
	);
	let look_brief = look.brief();
	assert!(look_brief.prompt.contains("standing look"));
}

#[test]
fn the_report_lands_in_audits_by_day_and_host_and_the_answer_is_its_first_lines() {
	let job = AuditJob {
		layers: vec!["summary"],
		asked: String::new(),
		hostname: "bench.internal".to_string(),
		date: "2026-12-06".to_string(),
	};
	assert!(
		job.report_path()
			.ends_with("audits/2026-12-06-bench.internal.md"),
		"{}",
		job.report_path().display()
	);
	let report = "host_audit summary · asked 2026-12-06\nlisteners · nothing out of the \
			ordinary\nunreadable: nothing\nThis is the machine telling on itself.";
	// A run that ended with a final report: that prose is the report, and what it said on \
	// the way is not.
	let said = job
		.finished(&briefed(
			&format!("reading the listeners first.\n[[FINAL]]:{report}"),
			Some(report),
		))
		.unwrap();
	assert!(said.contains("its first lines"), "{said}");
	assert!(
		said.lines()
			.any(|line| line.contains("listeners · nothing")),
		"{said}"
	);
	// The written file is the final report whole.
	let written = std::fs::read_to_string(job.report_path()).unwrap();
	assert_eq!(written, report);
	// A run that ended without one: everything it wrote is kept.
	job.finished(&briefed("one paragraph, and no marker", None))
		.unwrap();
	let written = std::fs::read_to_string(job.report_path()).unwrap();
	assert_eq!(written, "one paragraph, and no marker");
	let _ = std::fs::remove_file(job.report_path());
}

/// A briefed run's report as the runner hands it back.
fn briefed(output: &str, final_report: Option<&str>) -> BriefedReport {
	BriefedReport {
		output: output.to_string(),
		final_report: final_report.map(str::to_string),
		cost_usd: 0.0,
		tokens_used: 0,
		cached_tokens: 0,
	}
}

#[test]
fn a_hostname_that_could_not_be_read_makes_a_path_still() {
	let job = AuditJob {
		layers: Vec::new(),
		asked: String::new(),
		hostname: String::new(),
		date: "2026-12-06".to_string(),
	};
	assert!(job.report_path().ends_with("audits/2026-12-06-host.md"));
}

#[test]
fn the_usage_and_the_start_line_say_where_what_goes_and_what_it_costs() {
	let usage = usage_lines()
		.iter()
		.map(|line| line.to_string())
		.collect::<Vec<_>>()
		.join("\n");
	assert!(
		usage.contains("usage: /audit [layer…] [question]"),
		"{usage}"
	);
	assert!(usage.contains("layers: listeners processes"), "{usage}");
	assert!(usage.contains("at most $2.00"), "{usage}");
	assert!(
		usage.contains("no run of the audit calls a machine clean"),
		"{usage}"
	);
	let job = AuditJob {
		layers: vec!["logins"],
		asked: String::new(),
		hostname: "bench".to_string(),
		date: "2026-12-06".to_string(),
	};
	let start = start_lines(&job)
		.iter()
		.map(|line| line.to_string())
		.collect::<Vec<_>>()
		.join("\n");
	assert!(
		start.contains("goes to the model on this tab, so a local model keeps it here"),
		"{start}"
	);
	assert!(start.contains("audits/2026-12-06-bench.md"), "{start}");
}
