# Memory

One SQLite file, `memory.db`, in your data directory: `~/.local/share/refinery` on Linux (or
`$XDG_DATA_HOME/refinery`), `~/Library/Application Support/refinery` on macOS,
`%LOCALAPPDATA%\refinery` on Windows. It holds the notes, the ledger, the sources, and what the analysis tools record: the watches and
what they have seen, the competing-hypotheses matrices, the dossier's entities and relations,
the decisions `/decide` weighs, and
the games that have been played. [docs/ANALYSIS.md](ANALYSIS.md) covers those, and
[docs/WARGAMES.md](WARGAMES.md) the games. In brief:

- **Notes.** What the model chose to keep for a later session: a decision that was made, how
  something is done here, a fact the files do not state, a preference you expressed. A note is
  text, with its kind, where it came from, and when.
- **The ledger.** Counts, and only counts: every model call with its tokens, cost and latency, and
  every tool call with how it ended and how long it took, per agent.
- **The sources.** What the tools fetched: a page, a PDF by page, a feed item, a file added to
  the library, an API answer. Each is a dated snapshot with a number, so that a report can cite it
  as `[S12]` and a reader can check it.

Nothing else is in it. No prompt, no reply, no transcript, and no file of yours that a tool did
not fetch or you did not name for the library. The system prompt tells the model never to save a
secret or a key; that is an instruction, not a filter. The file is plain text on disk and never
leaves the machine. To be rid of one note, `/memory forget <id>` in the TUI or `refinery memory
forget <id>` in a shell; to be rid of all of it, delete the file.

The file is opened on a tab's first prompt, so starting refinery costs nothing here, and is
brought up to date from `crates/memory/migrations/` as it opens, by the memory crate's one
migrator. When it cannot be opened the harness runs as it
did before and says so once. To keep it closed:

```toml
[memory]
enabled = false
```

## Notes

| | |
|---|---|
| `kind` | `fact`, `how_to`, `decision` or `preference` |
| `scope` | `workspace`, for the directory refinery ran in (the default), or `global` |
| Size | 2,000 characters at the most |
| Identity | the same words in the same scope are one note, whichever kind a second call names |

The model saves and finds them with two tools. `remember` takes the text, its kind and where it
came from, so that a note can be checked later; with an `id` it changes that note instead of
adding one. `recall` takes words and returns the notes that match, five at the most by default and
ten at the very most, the best first.

```text
remember: saved as #1 (decision · workspace)
recall: 1 note(s), the best first. They may be stale: check before relying on them.
 #1 [decision · workspace] the ledger is one SQLite file (the user, 2026-12-04)
```

Both are ordinary tools at the approval gate: `remember` is a write and `recall` a read. The model
can add and change a note. Only you can remove one.

### How a search reads

The words are indexed by SQLite's FTS5 with Porter stemming, so "running" finds "run". A query is
cut to its words of two characters or more, minus a stop list, sixteen at the most. Every word is
looked for first; when that finds fewer notes than were asked for, each pair of words is tried, in
the order the words came. A note that shares only one word with a query is never a match. What is
found is ranked by `bm25()`.

Each time a note is found, a counter on it goes up, and its line says how many times it was found
before: `found once before`, `found twice before`, `found 12 times before`.

### The first prompt of a tab

Before a tab's first prompt goes to the model it is run through the same search, and up to three
notes are put in front of it:

```text
Notes saved in earlier sessions that match this request. They may be stale: check them against
what you see before relying on them.

#12 [decision · workspace] deploys go out on Tuesdays (the user, 2026-12-04)
```

On screen, the first time in a run, one line says where the file is and how many notes it holds;
under it, the notes that go with the prompt. A note is the model's word for it: nothing checks one
before it goes in front of a later prompt beyond that warning.

A later prompt in the same tab gets nothing: the notes are in the conversation by then, and the
model can call `recall`.

## The ledger

Every agent in a run writes to the ledger through hooks on the agent loop: the root under the name
`root`, and each delegated worker under its role's name.

| Table | One row per | Columns |
| :--- | :--- | :--- |
| `sessions` | a tab of a run | `tab`, `pid`, `workspace`, `opened_at` |
| `model_requests` | a model call | `agent`, `model`, the input, output, reasoning and cached tokens, `cost_usd`, `latency_ms` |
| `tool_runs` | a tool call | `agent`, `tool`, its approval class, `outcome` (`ok`, `error`, `denied`), `asked_user`, `duration_ms` |

`asked_user` is set when the approval gate put a call in front of you, or when a `shell` command
ran with a terminal to ask in. A call the gate refused is recorded at the end of its turn as
`denied` under the tool's name, since a refusal leaves no tool result to count.

`/usage` in the TUI shows this tab's. One line per agent for its model calls (the calls, tokens in,
out, cached and reasoned, and the dollars), one for its tool calls (how many ended `ok`, in an
`error` or `refused`, and whether you were asked, and how many times), then the tools refused, and
the whole file's total.

`refinery memory` reads the same file from a shell, for the workspace it is called from:

```bash
refinery memory stats            # notes by kind, what every run in the file has taken, by model
refinery memory search <words>   # the notes that match, the best first (10 at most)
refinery memory list [N]         # the N latest notes, 50 unless named
refinery memory forget <id>      # remove one note
refinery memory sources [N]      # the N latest sources kept, 30 unless named
refinery memory watch            # the watches, and when each is next due
refinery memory watch run [name] # run one watch, or everything that is due
refinery memory check <file>     # a report's citations and quotations, against the sources
```

A rehearsal of seven specialists, a skill loaded and a note saved, against a scripted stand-in
model, leaves this:

```text
$ refinery memory stats
file: ~/.local/share/refinery/memory.db
workspace: ~/.cache/rec/refinery
notes for this workspace and everywhere: 1 note
  decision     1
every run in this file: 2 sessions with model calls · 65 calls · 1.20M in · 41,600 out · $0.0000
  46 tool calls, 0 refused
by model:
  stand-in                     10 calls   $0.0000
  z-ai/glm-5.3                 55 calls   $0.0000

$ refinery memory search rehearsal
#1 [decision · workspace] rehearsals run on the free stand-in model, never on a paid one (the user, 2026-12-05; found 3 times before)
```

Read it as: two sessions, in which the root made ten model calls on the model it was started with
and the specialists fifty-five on the lead model they run on; 46 tool calls, none refused, and no
dollars because the stand-in reports no cost. The note was saved shortly before seven in the
evening in Kansas City and carries the next day's date.

## Sources

What a tool fetches is kept, so that a second run does not start from nothing and a claim can be
traced to what was actually read. `web_fetch` is the first tool that keeps; with `[memory]
enabled = false` nothing is kept and it reads as it did before.

A source has a number, a URL, where it came from (`web`, `wayback`, `feed`, `library` or `api`),
when it was fetched, a title and the SHA-256 of the bytes as they came. Its text is kept in units:
a block of about 4,000 characters for a page, cut where a paragraph ends, and a page for a PDF.
There is always at least one unit, and together they are the whole of what was fetched.

- **`web_fetch` keeps what it reads.** Its answer names the source and says how to cite it:
  `[S12] A title · https://… · fetched 2026-12-05T18:03:11Z · cite it as [S12]`. A page is read
  without its script, navigation, header, footer, asides and forms: the article if there is one,
  else the main part, else the body. A PDF of up to 16 MiB is read a page at a time and kept that
  way.
- **A copy fetched within the day is served again,** unless the call says `refresh: true`. There is
  no second request to the site, and a second run reads the same text. The answer says it is the
  copy.
- **Only what came whole is kept.** An answer that was cut off, or that was not a success, is not a
  source.
- **`source_search`** finds stored sources by their words, five at the most unless asked and eight
  at the very most, each with the unit that matched. **`source_open`** reads one by its number: a
  unit by its number, the unit that matches words, or the first. Both are reads at the approval
  gate.
- **The file keeps at most 256 MiB of text.** Past it, the oldest source goes first.

```text
$ refinery memory sources
1 source kept, 1 shown
 [S1] Collection plans · https://a.test/isr · web · fetched 2026-12-05 · 2 units
```

### The citation check

`/sources check <file>` in the TUI, or `refinery memory check <file>` in a shell, reads a Markdown
report with no model in it. Every `[S#]` has to be a stored source. Every passage in quotation
marks (five words or more), and every line of blockquote, has to be found in a source cited in its
own paragraph, or, where the paragraph cites none, in every source the report cites. Letter case,
quotation marks, dashes and emphasis are not held against it, and an ellipsis means words were
left out. This is the check on a report that does not hold:

```text
$ refinery memory check report.md
citations: 6, to 2 source(s) · 1 dangling · 4 of 5 quotations not found in a source cited with them
  line 9: [S99] is not a stored source
  line 3: `Russia has deployed additional ground batteries` is in none of the report's sources ([S1] [S2] [S99]); `russia has deployed additional ground batteries` was not found
  line 5: `Russia has deployed additional batteries` is in none of the sources cited here ([S1]); `russia has deployed additional batteries` was not found
  line 11: `nothing at all in blockquote form` is in none of the sources cited here ([S1]); `nothing at all in blockquote form` was not found
fetched within the day and cited nowhere here: 1
  [S3] uncited · https://a.test/uncited · web · fetched 2026-12-05
```

The shell command's exit code is nonzero when the report does not hold. The check is on citations,
not on truth: a quotation that is in its source can still be made to support a claim it does not
support.

## Decisions

`/decide` weighs a decision in the file, and what it weighs stays there: the question and the
options as `open` held them, the criteria with their weights, one score per option and criterion
with the reason it was given, the register of risks with their likelihood, impact and
mitigation, and the decision points that would reopen it, each with the watch it became, if one
was made ([docs/ANALYSIS.md](ANALYSIS.md) is the page for the run itself). The report a run
writes, `decisions/<slug>.md` under the workspace, is drawn from the same weighing the `show`
action reads, so the file on disk and the answer in the transcript cannot disagree; the tables
are read again the next time the question is asked, and a question already kept is not opened
twice.

Nothing in a decision decides anything: a score is an argument written down with its reason, and
not a measurement. A pair nobody scored is stored as no score at all, and every read of the
decision leaves it out of the totals rather than counting it as a zero.

## What to know

- **Times are UTC.** A note saved in the evening carries the next day's date.
- **One file, keyed by workspace.** Every workspace you run in writes to the same file. A
  `workspace` note is shown only when refinery runs in that directory again; a `global` one is
  shown everywhere.
- **Tabs record at once.** The file is in WAL mode, with a five-second wait on a busy write and
  four connections held. Beside `memory.db` there is a `memory.db-wal` and a `memory.db-shm`, and
  they can stay there after refinery closes: they are part of the file.
- **The model on this machine gets no tools for notes.** Its seven tools are unchanged, eight with
  a vision model beside it. The notes
  that match a first prompt still go in front of it, and its calls are still counted.
- **A write that fails stops the recording for that run,** and the TUI says so once. Nothing of
  the run is lost: the agent goes on.
- **`.sqlx/` is part of the source.** Every query is a `sqlx` macro, checked against the real
  schema when the crate is built. The hundred files under `.sqlx/`, at the repository's root, are
  what a build with no database reads — every crate reads that one folder, and no crate has a
  cache of its own — and CI never opens a database.
  [docs/DEVELOPMENT.md](DEVELOPMENT.md) says how to regenerate them.

## Not here yet

A transcript is not stored and cannot be searched. A note cannot be pinned to always go in front
of a prompt, and nothing ages one out. The ledger is a record, with no budget tied to it.

## For development

The tables are made by the seven files under `crates/memory/migrations/`, applied when the file
opens by the memory crate's one migrator, `MIGRATOR`. The notes are in
`crates/memory/src/notes.rs`, the ledger in `ledger.rs`, the sources in `sources.rs`, the
citation check in `cite.rs`, the watches in `watches.rs`, the matrices in `ach.rs`, the dossier
in `dossier.rs`, the decisions in `decisions.rs`, the games in `games.rs`, the tools for notes in
`tools.rs` and for sources in `source_tools.rs` — all beside `notes.rs` under
`crates/memory/src/`. The command line, `refinery memory`, is `src/loop_v1/memory_cli.rs` in the
application, beside the other command lines; and `/memory` with `/usage` is in
`src/loop_v1/agent/commands/memory.rs` and `/sources`, `/watch`, `/ach`, `/dossier`, `/redteam`,
`/decide` and `/audit` beside it.

No test opens the user's file. One that needs a store writes through `#[sqlx::test]` into its own
database under `target/sqlx/`, or installs a store of its own; with none installed, `open()`
answers that a test does not open one.
