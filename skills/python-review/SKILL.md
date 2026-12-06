---
name: python-review
description: Reading a Python project and saying what is wrong with it: types, correctness, packaging, async, tests, data frames and speed, each with the change that would fix it. Load for "Python", "mypy", "pyproject", "asyncio", "pytest", "pandas".
---

# Python review

## Read the project before its code

1. `pyproject.toml` first: the Python version, the build backend, the dependencies and where they are pinned, the extras, and the tool configuration. Then the lock file, if there is one.
2. What the linters and the type checker already say: `shell` for `ruff check`, `ruff format --check`, `mypy` or `pyright`, and `pytest -q`, with the tools this machine has and in the environment the project uses. Each command waits for the user's approval. Quote the message next to the finding.
3. Then the package: `read_directory`, `file_outline`, `code_context` and `grep` for where a function is defined and everywhere it is called.

## Types and correctness

1. Every public function annotated. A `dict` passed around as a record is a finding: a `dataclass`, a `TypedDict` or a model type says what it holds.
2. A `cast` or a `# type: ignore` is a finding unless a comment says why the type is known.
3. The usual bugs: a mutable default argument, `==` where `is` was meant or the reverse, a closure over a late binding, an `except` that swallows, a shadowed built-in, a naive `datetime.now()` where an aware one is needed.
4. Resources: a file or a connection opened without `with`. Paths as `pathlib`, not as strings joined by hand.

## Packaging and environments

1. A lock file for an application, ranges for a library. Say which the project is.
2. A source layout, an editable install for development, and one environment for the project. `uv` where it is on this machine; otherwise a virtual environment and a requirements file.
3. A notebook is not a package. Code that matters moves into the package and is imported from there.

## Async

1. One event loop, started once. `asyncio.run` inside a running loop is a finding.
2. Nothing that blocks on the loop: a request, a sleep, a file the size of memory. `asyncio.to_thread` for the blocking call.
3. Every await on the network has a timeout. A task group where several must succeed or fail together. A task that is cancelled cleans up after itself.

## Data and speed

1. A data frame: no row-by-row loop where a vectorised method exists, the right dtypes, a categorical where a string repeats. In pandas no chained assignment; in polars an expression, and a filter pushed to the scan.
2. Profile before changing: `cProfile`, or `py-spy` where it is on this machine. The line that takes the time is the finding; a guess is not.
3. Then the interpreter: the built-in data structures, a library that does the work in C, NumPy where a loop is numeric. Cython and a C extension come last.
4. The free-threaded build where the project is pure Python and the lock is the bottleneck, as the release notes describe it.

## The build chain of a change

1. Define, design, source, assemble, test and deploy: the industrial loop, and a project runs it too. Place each finding on it: a requirement nobody wrote down (define), a design that cannot hold (design), a dependency that is unmaintained, yanked or unlicensed (source), a package boundary, a base class or an optional dependency that does not compose (assemble), a test that would not catch it (test), a release, a version or a compatibility promise at risk (deploy).
2. The loop's rule: stay open while the design is still being learned, lock only when a change has earned a release, and reopen cheaply. A finding that would reopen a locked design ranks above one that would not, and its fix is the smallest change that keeps the next one cheap.
3. For the change you recommend, say what it has to reach before it is done, as a factory change reaches the bill of materials: the call sites, the tests, the documentation, the changelog.

## Sources and citations

- The documentation and the packaging guides: `docs_search` finds a page and `web_fetch` reads it. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- A linter's message and the command that produced it are the citation for a finding.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need non-public material, say so and call `escalate_blocker(summary, details)`.
- The code under review is the user's own, as the task names it. A command runs in that workspace and nowhere else.
- No edit is made here. The change is written out for the engineer who applies it.

## Report

- Findings ranked: a bug, then a type error, then the design, then speed, then style. One per line: `path:line`, what is wrong, and the change.
- Each finding with its evidence: the linter's message, the line, or the profile.
- Each finding on the build chain: the stage it belongs to, and whether its fix reopens a locked design or not.
