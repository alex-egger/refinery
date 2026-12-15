//! The pure side of the first run's search: the offers the screen starts from, how a hit of the
//! Hugging Face Hub reads on it, and how a pick the user confirmed is resolved against the
//! results and recorded. Nothing here reaches the network or the user's home — the loop does
//! that part and hands the words in.

use refinery_base::Error;
use refinery_models::hub::{Hit, PUBLISHERS, Quant};
use refinery_models::machine::{self, Fit, Machine};
use refinery_models::models::{self, Kind, Model, Picked};
use refinery_tui::{Offer, SearchHit, SearchQuant};

/// The offers of the first run, in the table's order: those not on this machine, each with how
/// it sits in `machine`. The chat models are one choice, of which the first on offer is ticked:
/// it is fetched, and it is the one that answers. The one that reads pictures starts ticked
/// beside it, and the one that draws waits to be asked for.
pub(super) fn offers_of(
	here: impl Fn(&'static Model) -> bool,
	machine: Machine,
) -> Vec<Offer> {
	let mut first_chat = true;
	models::all()
		.iter()
		.filter(|model| !here(model))
		.map(|model| {
			let mut offer = offer_of(model, machine);
			// The first chat model on offer is the one that answers to begin with; the rest of
			// its kind wait unticked.
			if model.kind == Kind::Chat {
				offer.ticked = first_chat;
				first_chat = false;
			}
			offer
		})
		.collect()
}

/// One offer for `model`, as `offers_of` writes it: its own words, then how it sits in
/// `machine` at the end of the line. The tick here only has to be right for the kinds that
/// start ticked; the screen itself makes a just-picked model exclusive and ticked, since it is
/// the chat model that answers.
pub(super) fn offer_of(model: &'static Model, machine: Machine) -> Offer {
	let fit = machine::fit(model.bytes(), machine);
	// Where the memory could not be read the model was not judged, and nothing is said of it.
	let blurb = match fit {
		Fit::Unknown => model.blurb.to_string(),
		Fit::Comfortable | Fit::Fits | Fit::Tight | Fit::TooBig => {
			format!("{} · {}", model.blurb, fit.word())
		}
	};
	Offer {
		id: model.id.to_string(),
		title: model.title.to_string(),
		bytes: model.bytes(),
		blurb,
		exclusive: model.kind == Kind::Chat,
		ticked: model.kind == Kind::Vision,
	}
}

/// A hit of the search as the first-run screen shows it: its row, and its quantisations with
/// the one Enter would fetch by default first — where the screen's cursor starts — and the rest
/// from the largest down.
pub(super) fn search_hit(hit: &Hit, machine: Machine) -> SearchHit {
	let mut ordered: Vec<&Quant> = hit.quants.iter().rev().collect();
	// The repository's files are smallest first; the default is put back in front of them.
	if let Some(default) = hit.default_quant() {
		ordered.retain(|quant| quant.file != default.file);
		ordered.insert(0, default);
	}
	SearchHit {
		repo: hit.repo.clone(),
		title: hit.title.clone(),
		note: hit.note(machine),
		moe: hit.is_moe(),
		quants: ordered
			.into_iter()
			.map(|quant| SearchQuant {
				file: quant.file.clone(),
				note: hit.quant_note(quant, machine),
				heading: format!("Install {}?", hit.picked_title(quant)),
				confirm: hit.confirm(quant, machine),
			})
			.collect(),
	}
}

/// What the screen says when a search came back with nothing: what was asked, and who is
/// listed, so the empty result reads as the list's edge and not as a fault. No words is the
/// question of the popular ones, and is answered as such.
pub(super) fn nothing_line(words: &str) -> String {
	let listed = PUBLISHERS.join(", ");
	if words.is_empty() {
		format!("Nothing was offered from {listed}.")
	} else {
		format!("Nothing was offered for “{words}” from {listed}.")
	}
}

/// Resolve a pick the user confirmed against the hits the screen showed, and record it with
/// `pick`: the hit by its repository, the file by its name, and the model made of the two. An
/// error is a sentence for the screen, where the repository was not among the results or the
/// file is not one of the repository's, and the screen stays on its confirmation.
pub(super) fn record(
	found: &[Hit],
	repo: &str,
	file: &str,
	machine: Machine,
	pick: impl FnOnce(Picked) -> Result<&'static Model, Error>,
) -> Result<Offer, String> {
	let hit = found
		.iter()
		.find(|hit| hit.repo == repo)
		.ok_or_else(|| format!("{repo} is not among what the search offered."))?;
	let quant = hit
		.quant(file)
		.ok_or_else(|| format!("{file} is not a file of {repo}."))?;
	let model = pick(models::hub_pick(hit, quant)).map_err(|error| error.to_string())?;
	Ok(offer_of(model, machine))
}

#[cfg(test)]
mod tests;
