//! `refinery setup`: from nothing to answering, without opening the UI.
//!
//! With flags it is a script: a key is saved, or models are fetched. With neither, and a
//! terminal, it asks which. It reads and writes the same files a session does, and says what
//! the next start will do with what it wrote — including when something else would win.

use std::{
	io::{IsTerminal, Write, stdin},
	process::ExitCode,
};

use crate::{
	cli::SetupArgs,
	doctor::{self, USER_CONFIG_PLACE},
};
use refinery_base::dotenv;
use refinery_models::models::{self, Model};

/// Save a key, and say what the next start will do with it.
pub(crate) fn save(
	key: &str,
	base_url: Option<&str>,
	provider: Option<&str>,
) -> Result<(), String> {
	let saved = dotenv::save_api_key(key, base_url, provider)?;
	println!(
		"The key is saved in {} as {}.",
		saved.path.display(),
		saved.provider
	);
	if saved.dropped_local {
		println!(
			"  `provider = \"local\"` was taken out of that file: it would have kept the key unused."
		);
	}
	let probe = dotenv::probe();
	match (probe.chosen, &probe.forced_local) {
		(Some(USER_CONFIG_PLACE), _) => println!("  The next start answers through it."),
		(Some(index), _) => println!(
			"  It is not the key the next start uses: {} comes first.",
			probe.places[index].name
		),
		(None, Some(why)) => {
			println!("  It is not used: {why} asks for the model on this machine.")
		}
		(None, None) => println!("  Nothing read it back: run `refinery doctor`."),
	}
	Ok(())
}

/// Which models a `--local` run fetches: the chat model that answers, and with `--all` every
/// model there is.
pub(crate) fn wanted_for(all: bool) -> Vec<&'static Model> {
	if all {
		models::MODELS.iter().collect()
	} else {
		vec![models::answering()]
	}
}

/// The flags that only mean something beside a key.
pub(crate) fn beside_a_key(
	base_url: Option<&str>,
	provider: Option<&str>,
	key_given: bool,
) -> Result<(), String> {
	if (base_url.is_some() || provider.is_some()) && !key_given {
		return Err(
			"--base-url and --provider go with a key: pass --key or --key-stdin".to_string(),
		);
	}
	Ok(())
}

/// The engine that serves the models on this machine, and each of `wanted` after it, telling how
/// far each file has come down: what `--local` and `doctor --fetch` bring, so that the next
/// start answers with nothing left to download.
pub(crate) fn fetch_with_engine(wanted: &[&'static Model]) -> Result<(), String> {
	let runtime = tokio::runtime::Runtime::new()
		.map_err(|e| format!("could not start the runtime: {e}"))?;
	refinery_base::install_tls_provider();
	runtime.block_on(async {
		refinery_models::local::fetch_engine().await?;
		fetch_each(wanted).await
	})
}

/// Each of `wanted` that is not here yet, fetched.
async fn fetch_each(wanted: &[&'static Model]) -> Result<(), String> {
	for model in wanted {
		if models::installed(model) {
			println!("{} is here already.", model.title);
			continue;
		}
		println!(
			"Fetching {} ({}).",
			model.title,
			models::size(model.bytes())
		);
		// Chosen before it is fetched, so that a start cut short fetches it again without asking.
		models::want(model, true)?;
		let mut last = u8::MAX;
		models::install(model, |progress| {
			let percent = (progress.done.saturating_mul(100) / progress.total.max(1)) as u8;
			if percent != last {
				last = percent;
				eprint!("\r  {percent:>3}%  {}", progress.file.at);
				let _ = std::io::stderr().flush();
			}
		})
		.await?;
		eprintln!();
		println!("{} is here.", model.title);
	}
	Ok(())
}

/// Do what the flags ask for, or ask when there are none.
pub fn run_setup(args: &SetupArgs) -> ExitCode {
	let key_given = args.key.is_some() || args.key_stdin;
	if let Err(error) = beside_a_key(
		args.base_url.as_deref(),
		args.provider.as_deref(),
		key_given,
	) {
		eprintln!("refinery setup: {error}");
		return ExitCode::FAILURE;
	}
	if key_given {
		return match read_key(args)
			.and_then(|key| save(&key, args.base_url.as_deref(), args.provider.as_deref()))
		{
			Ok(()) => ExitCode::SUCCESS,
			Err(error) => {
				eprintln!("refinery setup: {error}");
				ExitCode::FAILURE
			}
		};
	}
	if args.local {
		return match fetch_with_engine(&wanted_for(args.all)) {
			Ok(()) => {
				println!("Start refinery to use it.");
				ExitCode::SUCCESS
			}
			Err(error) => {
				eprintln!("refinery setup: {error}");
				ExitCode::FAILURE
			}
		};
	}
	ask()
}

/// The key from the flags, or the first line of standard input.
fn read_key(args: &SetupArgs) -> Result<String, String> {
	if let Some(key) = &args.key {
		return Ok(key.clone());
	}
	let mut key = String::new();
	stdin()
		.read_line(&mut key)
		.map_err(|e| format!("could not read the key from standard input: {e}"))?;
	let key = key.trim().to_string();
	if key.is_empty() {
		return Err("no key came in on standard input".to_string());
	}
	Ok(key)
}

/// Ask, on a terminal: a key, or the models to fetch.
fn ask() -> ExitCode {
	if !stdin().is_terminal() {
		eprintln!(
			"refinery setup: with no terminal there is nothing to ask on. Pass --key-stdin to save a key, or --local to fetch the model on this machine."
		);
		return ExitCode::FAILURE;
	}
	println!("{}", doctor::headline(&doctor::gather()));
	println!();
	println!("Paste an API key, or press Enter to answer with the model on this machine.");
	let key = match read_secret("API key: ") {
		Ok(key) => key,
		Err(error) => {
			eprintln!("refinery setup: {error}");
			return ExitCode::FAILURE;
		}
	};
	if let Some(key) = key {
		return match save(&key, None, None) {
			Ok(()) => ExitCode::SUCCESS,
			Err(error) => {
				eprintln!("refinery setup: {error}");
				ExitCode::FAILURE
			}
		};
	}

	// Which chat model answers is the user's to say; the other two are asked for by name.
	let chat = ask_which_chat();
	if let Err(error) = models::answer_with(chat) {
		eprintln!("refinery setup: {error}");
		return ExitCode::FAILURE;
	}
	let mut wanted: Vec<&'static Model> = vec![chat];
	for model in [models::vision(), models::draw()] {
		if models::installed(model) {
			println!("{} is here already.", model.title);
			continue;
		}
		let question = format!(
			"Fetch {} ({}, {})? [y/N] ",
			model.title,
			models::size(model.bytes()),
			model.blurb
		);
		if ask_yes_no(&question, false) {
			wanted.push(model);
		}
	}
	match fetch_with_engine(&wanted) {
		Ok(()) => {
			println!("Start refinery to use it.");
			ExitCode::SUCCESS
		}
		Err(error) => {
			eprintln!("refinery setup: {error}");
			ExitCode::FAILURE
		}
	}
}

/// Which chat model answers, asked on a terminal: a number names one, and anything else keeps
/// the one that answers now.
fn ask_which_chat() -> &'static Model {
	let answering = models::answering();
	println!(
		"Which model should answer? Enter keeps {}.",
		answering.title
	);
	for (index, model) in models::chats().enumerate() {
		let here = if models::installed(model) {
			" · here"
		} else {
			""
		};
		println!(
			"  {} {:<20} {:>8}{here}",
			index + 1,
			model.title,
			models::size(model.bytes())
		);
	}
	print!("Model [1-{}]: ", models::chats().count());
	let _ = std::io::stdout().flush();
	let mut answer = String::new();
	if stdin().read_line(&mut answer).is_err() {
		return answering;
	}
	answer
		.trim()
		.parse::<usize>()
		.ok()
		.and_then(|number| number.checked_sub(1))
		.and_then(|index| models::chats().nth(index))
		.unwrap_or(answering)
}

/// A yes-or-no question, answered with a line; anything but yes or no is the default.
fn ask_yes_no(question: &str, default: bool) -> bool {
	print!("{question}");
	let _ = std::io::stdout().flush();
	let mut answer = String::new();
	if stdin().read_line(&mut answer).is_err() {
		return default;
	}
	match answer.trim().to_ascii_lowercase().as_str() {
		"y" | "yes" => true,
		"n" | "no" => false,
		_ => default,
	}
}

/// Read a line on the terminal without echoing it. Nothing is drawn in its place: the terminal
/// is taken raw, so what is typed never reaches the screen.
fn read_secret(prompt: &str) -> Result<Option<String>, String> {
	use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, read};
	print!("{prompt}");
	let _ = std::io::stdout().flush();
	crossterm::terminal::enable_raw_mode()
		.map_err(|e| format!("could not take the terminal: {e}"))?;
	let mut typed = String::new();
	let answer = loop {
		match read() {
			Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => match key.code {
				KeyCode::Esc => break None,
				KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
					break None;
				}
				KeyCode::Enter => break Some(std::mem::take(&mut typed)),
				KeyCode::Backspace => {
					typed.pop();
				}
				KeyCode::Char(c) => typed.push(c),
				_ => {}
			},
			Ok(Event::Paste(pasted)) => typed.push_str(&pasted),
			Ok(_) => {}
			Err(error) => {
				let _ = crossterm::terminal::disable_raw_mode();
				return Err(format!("could not read the key: {error}"));
			}
		}
	};
	let _ = crossterm::terminal::disable_raw_mode();
	println!();
	Ok(answer
		.map(|key| key.trim().to_string())
		.filter(|key| !key.is_empty()))
}

#[cfg(test)]
mod tests;
