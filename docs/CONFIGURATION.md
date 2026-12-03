# Configuration

refinery needs one API key and finds it on its own. The first place that has one wins:

| # | Where | What it reads |
|---|-------|---------------|
| 1 | The environment, then a `.env` file | `REFINERY_API_KEY`, with `REFINERY_BASE_URL` and `REFINERY_MODEL` |
| 2 | `.env.toml` in the current directory or its parents | `personal` and `or_url` |
| 3 | A `.env` file in the project | `OPENAI_API_KEY`, then `ANTHROPIC_API_KEY` |
| 4 | Your config file | `personal` and `or_url` |
| 5 | The environment | `OPENAI_API_KEY`, then `ANTHROPIC_API_KEY` |

So the shortest path in is:

```bash
export OPENAI_API_KEY=...      # or ANTHROPIC_API_KEY
cargo run --release --locked
```

The exported keys come last on purpose: they sit in a shell for every tool to share, and should not
quietly replace a provider this one was pointed at.

A variable already exported wins over the same one in a `.env` file. The address travels with the
key: `OPENAI_BASE_URL` is only read from the place the key came from, so a key is never sent to an
address that some other file chose.

"The project" is the current directory and its parents, up to seven levels and never above your home
directory. "Your config file" is `config.toml` in `~/.config/refinery/` (Linux, or
`$XDG_CONFIG_HOME/refinery`), `~/Library/Application Support/refinery/` (macOS) or
`%APPDATA%\refinery\` (Windows). An older `~/.env.toml` is still found too.

## Environment variables

| Variable | Read beside it | Defaults |
|---|---|---|
| `OPENAI_API_KEY` | `OPENAI_BASE_URL`, `OPENAI_MODEL` | api.openai.com, `gpt-5.4-mini` |
| `ANTHROPIC_API_KEY` | `ANTHROPIC_BASE_URL`, `ANTHROPIC_MODEL` | api.anthropic.com, `claude-haiku-4-5` |
| `REFINERY_API_KEY` | `REFINERY_BASE_URL`, `REFINERY_MODEL` | OpenAI, or Anthropic for a key starting `sk-ant-` |

## Config file

Settings that are not the key (`[budget]`, `[swarm]`, `[mcp]`, …) layer: your config file first,
then the project's `.env.toml` on top of it. Keys are matched case-insensitively, and
`api_key`/`base_url` work in place of `personal`/`or_url`.

```toml
personal = "sk-..."                       # with no address: OpenAI's, or Anthropic's when it starts with sk-ant-
or_url = "https://openrouter.ai/api/v1"   # any endpoint that speaks the OpenAI API
# provider = "anthropic"                  # or "openai", or "compatible" (the default when or_url is set)

# Optional session defaults
model = "kimi"        # "kimi", "glm", "cheap", or any "provider/model-id"
verbosity = "verbose"  # "verbose", "full", or "compact"
```

Every setting is listed with its default in [.env.toml.example](../.env.toml.example). Template
files (`*.example`, `*.sample`, `*.template`) are never loaded as live configuration, and the
workspace sandbox blocks tool access to real credential files. See
[docs/SWARM_RUNBOOK.md](SWARM_RUNBOOK.md) for operator procedures and
[docs/RSI_HANDOFF.md](RSI_HANDOFF.md) for the extension workflow.
