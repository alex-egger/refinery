# Configuration (.env.toml)

At startup, `Env::new()` searches the current directory and up to 7 ancestor levels for `.env.toml` before entering raw terminal mode:

```toml
# Model provider credentials (keys are matched case-insensitively)
personal = "sk-..."
or_url = "https://openrouter.ai/api/v1"

# Optional typed session defaults
model = "kimi"        # "kimi", "glm", "cheap", or any "provider/model-id"
verbosity = "verbose"  # "verbose", "full", or "compact"
```

> **Secret-safe handoff**: copy `.env.toml.example` to a local, gitignored `.env.toml` and fill in real
> values there. Discovery deliberately ignores `*.example` / `*.sample` / `*.template` files, and the
> workspace sandbox blocks tool access to real credential files. See [docs/SWARM_RUNBOOK.md](SWARM_RUNBOOK.md)
> for operator procedures and [docs/RSI_HANDOFF.md](RSI_HANDOFF.md) for the extension workflow.

