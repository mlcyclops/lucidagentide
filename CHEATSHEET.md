# LucidAgentIDE — cheatsheet

## Start it (the easy way)

**Double-click `LucidAgentIDE.bat`.** It checks dependencies + PATH + provider
keys, lets you pick a model, launches omp with the security gate in its own
window, and stays open as a control panel to switch model/provider, view
dashboards, and check status.

```
LucidAgentIDE.bat            # interactive control panel
LucidAgentIDE.bat doctor     # just run the dependency check
LucidAgentIDE.bat dashboard  # just render the security dashboard
```

Pick **G) Desktop GUI** to launch the windowed app (gated chat + live security &
memory dashboards) — the native Electron app if it's installed, otherwise the
browser GUI (it opens automatically at http://localhost:5319).

On a fresh machine, pick **9) Setup / install missing dependencies** — it
installs bun, uv, omp, and the project deps (only what's missing). Every block
the gate makes in omp is logged to `agent_obs.duckdb`, so the dashboard fills in
with real findings as you use it (demo data until the first block).

## Inside omp (the agent window)

| You type | What happens |
| --- | --- |
| `/lucid:help` | quickstart for the security harness + commands |
| `/lucid:scan <text>` | scan text for hidden-Unicode prompt injection; the agent reads the findings |
| `/lucid:dashboard` | show the security dashboard in the TUI |
| `/lucid:memory` | show the **memory & context** dashboard (context window, KV-cache, compaction, semantic memory) |
| `!bun run dashboard:tui` | instant security dashboard, no agent turn |
| `!bun run memory:tui` | instant memory & context dashboard, no agent turn |
| `!bun run dashboard:web` | live **browser** dashboard (security + memory) at http://localhost:4317 |
| `!bun run demo-P2.4` | live demo: a poisoned tool call is blocked |
| `!bun test harness` | run the test suite |
| `Ctrl+P` | **switch model live** (cycles `--models`) · `/usage` token usage · `?` shortcuts |

The gate is always on (`lucid tui` loads it and refuses to start without it): every tool call
is scanned, and quarantined content is blocked fail-closed.

## Switching model / provider

omp's model is fixed when the process starts (`--model`). Two ways to change it:

- **Live, inside omp:** press **Ctrl+P** to cycle the models passed via `--models`
  (the launcher seeds `claude-opus-4-8,claude-sonnet-4-6,claude-haiku-4-5`).
- **From the control panel:** **2** switch model / **3** switch provider — it then
  offers to **relaunch omp** so the new `--model` actually takes effect (a running
  session keeps its old model until relaunched). **1** relaunches any time.

Or relaunch omp directly:

```powershell
bun harness/launcher/lucid_acp.ts tui --model claude-opus-4-8   # most capable
bun harness/launcher/lucid_acp.ts tui --model claude-sonnet-4-6   # balanced
bun harness/launcher/lucid_acp.ts tui --model claude-haiku-4-5   # fast/cheap
```

Use the **full model id** (e.g. `claude-sonnet-4-6`), not the bare alias
`sonnet` — the alias can resolve to a retired id and 404.

## Auth — two ways, both detected

**OAuth login (Claude Pro/Max, ChatGPT, etc.)** — run `omp` once and use its
`/login`. omp stores the credential in its vault (`~/.omp/agent/agent.db`); no env
var needed. The launcher reads the vault and shows e.g. `[ OK ] anthropic (OAuth
login)`, so it won't nag for a key you don't have. Check it any time:

```bash
bun run tools/omp_auth_status.ts        # which providers you're logged into
```

**API key (environment variable)** — the alternative if you're not using OAuth:

| Provider | Env var |
| --- | --- |
| Anthropic | `ANTHROPIC_API_KEY` |
| OpenAI | `OPENAI_API_KEY` |
| OpenRouter | `OPENROUTER_API_KEY` |

```powershell
$env:ANTHROPIC_API_KEY = "sk-ant-..."      # this session
setx ANTHROPIC_API_KEY "sk-ant-..."         # persist (new terminals)
```

## Current Anthropic models

`claude-opus-4-8` (most capable) · `claude-sonnet-4-6` (balanced) ·
`claude-haiku-4-5` (fast/cheap).
