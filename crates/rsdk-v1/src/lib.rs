use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::ops::Deref;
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
	const skip_dirs: &[&str] = &["venv", "target", "node_modu", ".loop", ".git"];

	fn home() -> PathBuf;
	fn cwd() -> PathBuf;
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
				if Self::skip_dirs.iter().any(|pat| n.contains(pat)) {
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

	fn home() -> PathBuf {
		env::home_dir().expect("no home dir found")
	}

	fn cwd() -> PathBuf {
		env::current_dir().expect("unable to read cwd")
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
	fn sh(cmd: &str) -> Self {
		let args: Vec<_> = cmd.trim().split_whitespace().collect();
		let mut proc = Command::new(&args[0]);
		proc.args(&args[1..]);
		proc
	}

	fn pipe(mut self, proc2: &str) -> Result<Self> {
		let mut proc1 = self.spawn()?;
		let mut proc2 = Self::sh(proc2);
		proc2.stdin(proc1.stdout.take().unwrap());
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
		    Command::sh(format!($cmd))
	  };

    ($($cmd:expr),+) => {
        [$(
            cmd!($cmd)
        ),+]
    };
}

#[macro_export]
macro_rules! shx {
	  ($cmd:expr) => {
		    cmd!($cmd).status();
	  };

    ($($cmd:expr),+) => {
        $(
            shx!($cmd);
        )+
    }
}

// work in progress
#[macro_export]
macro_rules! include_dir {
	($dir:expr) => {
		map_dir($dir)
	};
}

// include dir macro func, return map of file pathbufs and their contents
fn map_dir(dir: impl AsRef<Path>) -> BTreeMap<PathBuf, String> {
	let files = dir.walkdir().expect("map dir macro failed");
	let map = files
		.into_iter()
		.map(|p| {
			let src = p.read_string()?;
			Ok((p, src))
		})
		.collect::<Result<BTreeMap<_, _>>>()
		.expect("failed to run include dir macro");

	map
}
