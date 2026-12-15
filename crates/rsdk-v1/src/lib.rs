#![forbid(unsafe_code)]

//! A shorter way to run commands and to walk paths: `Command::sh("ls -la")`, and `ls`,
//! `walkdir`, `find` and `grep` on anything that is a path.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs};

use regex::Regex;

type AnyError = Box<dyn Error + Send + Sync>;
pub type Result<T> = core::result::Result<T, AnyError>;

pub trait PathExt {
	fn ls(&self) -> Result<Vec<PathBuf>>;
	fn walkdir(&self) -> Result<Vec<PathBuf>>;
	fn find(&self, pred: impl Fn(&Path) -> bool) -> Result<Vec<PathBuf>>;

	fn read_string(&self) -> Result<String>;
	fn read(&self) -> Result<Vec<u8>>;
	fn grep(&self, pat: &Regex) -> Result<Vec<String>>;

	fn name(&self) -> &str;
	fn ext(&self) -> &str;

	// eventually this becomes a gitignore finder
	const SKIP_DIRS: &[&str] = &["venv", "target", "node_modu", ".loop", ".git"];

	/// This account's home directory, or an error when the machine has none.
	fn home() -> Result<PathBuf>;
	/// The directory the process is working in.
	fn cwd() -> Result<PathBuf>;
	fn tmp() -> PathBuf;

	// changes to the dir of the given path
	fn change_dir(&self) -> Result<()>;
	// fn cd_crate_dir(&self) -> Result<()>;
	// fn cd_exe_file_dir(&self) -> Result<()>;
}

pub trait ProcExt: Sized {
	fn sh(cmd: &str) -> Self;
	fn pipe(self, proc2: &str) -> Result<Self>;
	fn redirect(self, stdout: impl Into<Stdio>) -> Self;
	fn which(prog: &str) -> Option<Self>;
}

impl<T: AsRef<Path>> PathExt for T {
	fn ls(&self) -> Result<Vec<PathBuf>> {
		Ok({
			self.as_ref()
				.read_dir()?
				.map(|e| Ok(e?.path()))
				.collect::<Result<Vec<_>>>()?
		})
	}

	fn walkdir(&self) -> Result<Vec<PathBuf>> {
		let mut files = vec![];
		for p in self.ls()? {
			if p.is_dir() {
				let n = p.to_string_lossy();
				if Self::SKIP_DIRS.iter().any(|pat| n.contains(pat)) {
					continue;
				}
				let mut recursed = p.walkdir()?;
				files.append(&mut recursed);
			} else if p.is_file() {
				files.push(p);
			}
		}
		Ok(files)
	}

	fn find(&self, pred: impl Fn(&Path) -> bool) -> Result<Vec<PathBuf>> {
		Ok(self.walkdir()?.into_iter().filter(|p| pred(p)).collect())
	}

	fn read_string(&self) -> Result<String> {
		Ok(fs::read_to_string(self)?)
	}

	fn read(&self) -> Result<Vec<u8>> {
		let bytes = fs::read(self)?;
		Ok(bytes)
	}

	fn grep(&self, pat: &Regex) -> Result<Vec<String>> {
		let haystack = self.read_string()?;
		let matches = pat
			.find_iter(&haystack)
			.map(|s| s.as_str().to_string())
			.collect();
		Ok(matches)
	}

	fn name(&self) -> &str {
		self.as_ref()
			.file_name()
			.and_then(|os| os.to_str())
			.unwrap_or("")
	}

	fn ext(&self) -> &str {
		self.as_ref()
			.extension()
			.and_then(|s| s.to_str())
			.unwrap_or("")
	}

	fn home() -> Result<PathBuf> {
		env::home_dir().ok_or_else(|| "no home directory was found".into())
	}

	fn cwd() -> Result<PathBuf> {
		Ok(env::current_dir()?)
	}

	fn tmp() -> PathBuf {
		env::temp_dir()
	}

	fn change_dir(&self) -> Result<()> {
		env::set_current_dir(self)?;
		Ok(())
	}
}

impl ProcExt for Command {
	/// A command as it is typed, split on its whitespace; no shell reads it. An empty command
	/// is built, and starting it fails as a program that is not there does.
	fn sh(cmd: &str) -> Self {
		let mut words = cmd.split_whitespace();
		let mut proc = Command::new(words.next().unwrap_or(""));
		proc.args(words);
		proc
	}

	/// The first command's output becomes the second's input. The first is started here; the
	/// second is returned, ready to run.
	fn pipe(mut self, proc2: &str) -> Result<Self> {
		self.stdout(Stdio::piped());
		let mut proc1 = self.spawn()?;
		let mut proc2 = Self::sh(proc2);
		let stdout = proc1
			.stdout
			.take()
			.ok_or("the first process was started with nothing to pipe from")?;
		proc2.stdin(stdout);
		// Only the second command leaves this function, so the first is waited for from a
		// thread of its own: a child nobody waits for stays behind as a zombie.
		std::thread::spawn(move || {
			let _status = proc1.wait();
		});
		Ok(proc2)
	}

	fn redirect(mut self, stdout: impl Into<Stdio>) -> Self {
		self.stdout(stdout);
		self
	}

	fn which(prog: &str) -> Option<Self> {
		let cmd = Command::new("which").arg(prog).output().ok()?;
		let status = cmd.status.success();

		if status {
			Some(Command::new(prog))
		} else {
			None
		}
	}
}

#[macro_export]
macro_rules! cmd {
  ($cmd:expr) => {
	    <::std::process::Command as $crate::ProcExt>::sh(&$cmd)
  };

    ($($cmd:expr),+) => {
        [$(
            $crate::cmd!($cmd)
        ),+]
    };
}

#[macro_export]
macro_rules! shx {
  ($cmd:expr) => {
	    $crate::cmd!($cmd).status()
  };

    ($($cmd:expr),+) => {
        $(
            $crate::shx!($cmd);
        )+
    };
}

// work in progress
#[macro_export]
macro_rules! include_dir {
	($dir:expr) => {
		$crate::map_dir($dir)
	};
}

/// Every file under a directory, with what it holds.
pub fn map_dir(dir: impl AsRef<Path>) -> Result<BTreeMap<PathBuf, String>> {
	dir.walkdir()?
		.into_iter()
		.map(|p| {
			let src = p.read_string()?;
			Ok((p, src))
		})
		.collect()
}

#[cfg(test)]
mod tests;
