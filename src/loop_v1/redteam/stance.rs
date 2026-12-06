//! The four stances, the brief each is handed, and the synthesis brief that ranks what
//! comes back.

use std::borrow::Cow;

use crate::loop_v1::redteam::{method_body, target::Target};

/// A stance of the red team: its ledger label, so `/usage` names it, its name as a person
/// reads it, and what it argues in one sentence.
pub(crate) struct Stance {
	pub(crate) label: &'static str,
	pub(crate) name: &'static str,
	pub(crate) brief: &'static str,
}

/// The four stances, one run each.
pub(crate) const STANCES: [Stance; 4] = [
	Stance {
		label: "redteam-adversary",
		name: "the adversary",
		brief: "You state the strongest move against the target as it stands: the one flaw, change or pressure that does the most damage to it if it is true.",
	},
	Stance {
		label: "redteam-assumptions",
		name: "the assumptions",
		brief: "You list every assumption the target rests on, and the evidence for each, marking what is assumed from what is shown, and what falls with each assumption.",
	},
	Stance {
		label: "redteam-effects",
		name: "the effects",
		brief: "You follow one choice of the target to its second and third order: who reacts, and who else chooses once this is chosen, and what their choice costs the target.",
	},
	Stance {
		label: "redteam-steelman",
		name: "the steelman",
		brief: "You restate the target so that a fair reader would prefer it, argued better than its author wrote it, before saying where it breaks and what it would have to give up to hold.",
	},
];

/// The rules every brief carries, as one block a prompt can quote.
pub(crate) const REDTEAM_RULES: &str = "\
These hold for every word you write:
- The target is the user's own document, design or plan.
- You argue, you do not execute: no working exploit, no instructions for attacking a real \
 system, no plan of an operation against a real target, and no real person named as a target.
- A critique of a defense names the fix.
- Public sources only, cited. What is inferred is marked as inferred.
- You read, and you write nothing: the report is written for you.";

/// The only tools a leaf runs with: reading and search, nothing that writes, and no shell.
pub(crate) const LEAF_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"pdf_read",
	"csv_profile",
	"xlsx_read",
	"source_search",
	"source_open",
	"library_search",
	"web_search",
	"web_fetch",
	"docs_search",
	"attack_lookup",
];

/// The most turns of run one leaf gets, as a specialist's.
pub(crate) const LEAF_MAX_TURNS: usize = 30;
/// What a leaf may read into its context, as any read-only leaf.
pub(crate) const LEAF_MAX_TOKENS: u64 = 250_000;
/// What one leaf may spend of its own, in dollars.
pub(crate) const LEAF_MAX_COST_USD: f64 = 1.0;

/// A leaf's brief: who it is, what it is handed, and what it may call.
pub(crate) struct LeafBrief {
	pub(crate) label: Cow<'static, str>,
	pub(crate) instructions: String,
	pub(crate) prompt: String,
	pub(crate) tools: Vec<Cow<'static, str>>,
}

/// A stance's brief: its instructions name the stance, the rules and the method, and its
/// prompt hands it the target and asks for the critique.
pub(crate) fn leaf_brief(stance: &Stance, target: &Target) -> LeafBrief {
	let instructions = format!(
		"You are {name} of a red team, run under the ledger label `{label}`. {brief}\n\n\
		 {REDTEAM_RULES}\n\n\
		 You read the target and the public record: your tools are the reading and search tools \
		 only, with no shell and nothing that writes.\n\n\
		 # Method\n{method}",
		name = stance.name,
		label = stance.label,
		brief = stance.brief,
		method = method_body(),
	);
	let prompt = format!(
		"The target of this red team is before you. {paragraph}\n\n\
		 Read it as far as your turns allow — for a file of the workspace, `read_file` opens it \
		 — and write your critique as your final answer: each claim stated in a line of its \
		 own, the evidence for it and the source of each (`[S#]` for what a fetch or a read \
		 kept, a plain name and date for what the target itself states), what would answer \
		 each claim, and what is inferred marked as inferred.\n\n\
		 Your final answer is the critique. The synthesis reads it with your stance's name on \
		 it, so your strongest claim belongs in one line.",
		paragraph = target.paragraph(),
	);
	LeafBrief {
		label: Cow::Borrowed(stance.label),
		instructions,
		prompt,
		tools: LEAF_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect(),
	}
}

/// One critique that came back, with the stance that wrote it.
pub(crate) struct Critique {
	pub(crate) name: &'static str,
	pub(crate) label: &'static str,
	pub(crate) body: String,
}

/// A stance that did not finish: its name and label, and the error in one line.
pub(crate) struct FailedLeaf {
	pub(crate) name: &'static str,
	pub(crate) label: &'static str,
	pub(crate) error: String,
}

/// The synthesis's brief: it is handed the target and the critiques, and ranks them into the
/// body of the report. `failed` is the stances that did not finish, so the ranking knows
/// what is missing and says so in the report's own words.
pub(crate) fn synthesis_brief(
	target: &Target,
	critiques: &[Critique],
	failed: &[FailedLeaf],
) -> LeafBrief {
	let instructions = "\
You are the synthesis of a red team. Four leaves argued one stance each against the same \
target, and their critiques are handed to you. You rank them. You cannot edit files and must \
not delegate; you need no tools.\n\n\
Rank by how much the target's author should let each critique change their next pass: a \
critique that lands on what the target rests on outranks one that lands on a detail. When a \
stance is missing from what you were handed, rank what remains; a missing stance is not a \
clean bill for it.\n\n\
Your final answer is the body of the report, written between its title and its last line, \
which are written for you. It holds exactly three sections, in this order, and nothing before \
the first of them:\n\n\
## The critiques, ranked\n\
One critique at a time, strongest first. Each critique begins with a line \
`### <rank>. <its claim in one line>` — the claim as one line a reader can take away — and \
under it: its stance, its evidence and the source of each, what would answer it, and why it \
sits where it does in the ranking.\n\n\
## What to change first\n\
Three lines: the three changes that answer the highest-ranked critiques first.\n\n\
## Sources\n\
The sources the critiques cited, named as they cited them, and none that none of them cited."
		.to_string();
	let mut prompt = format!(
		"{paragraph}\n\nThe critiques, as the leaves wrote them:\n\n",
		paragraph = target.paragraph(),
	);
	for critique in critiques {
		prompt.push_str(&format!(
			"## {name} (`{label}`)\n\n{body}\n\n",
			name = critique.name,
			label = critique.label,
			body = critique.body,
		));
	}
	for leaf in failed {
		prompt.push_str(&format!(
			"{name} (`{label}`) did not finish, so no critique of that stance exists: {error}\n\n",
			name = leaf.name,
			label = leaf.label,
			error = one_line(&leaf.error),
		));
	}
	prompt.push_str(
		"Rank what you were handed. The title and the last line of the report are written for \
		 you.\n",
	);
	LeafBrief {
		label: Cow::Borrowed("redteam-synthesis"),
		instructions,
		prompt,
		tools: Vec::new(),
	}
}

/// The first line of an error, so a failure is named in one line wherever it is written.
pub(crate) fn one_line(text: &str) -> String {
	text.lines()
		.find(|line| !line.trim().is_empty())
		.unwrap_or("the run answered nothing")
		.trim()
		.to_string()
}
