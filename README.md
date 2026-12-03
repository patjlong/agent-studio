# Agent Studio

A Rust coordinator and native desktop app that let Hermes Agent and OpenClaw share one durable job queue across Windows and macOS.

**Integration pilot** · Rust, axum, SQLite and egui · [MIT license](LICENSE)

## What it does

- Queue a job for a specific harness or node, then follow its state and result from either machine.
- Keep jobs, worker leases and execution history in SQLite so the coordinator can recover its queue after a restart.
- Set up agent roles and teams in the desktop client, then review the full output at workflow handoffs.
- Review exact sender and recipient IDs and the full text before sending an internal message from the desktop.

## Why I built it

I was switching between two computers and two agent tools, and I wanted one place to see what was queued, what had actually run and who needed to review it. I also wanted a way to give a local model enough context to help without giving it the same authority I had as the operator.

## How I build with AI

I don't build with one coding assistant, or one assistant and its own sub-agents. In general I combine and orchestrate Codex, Claude Code, Gemini through Antigravity, Grok, local Qwen and Inkling 2 Mini models and other open source tools. Not every tool works on every project. On this one I directed the design and controls, and these tools built and reviewed it in the original Hybrid Agent Stack repo:

- Codex (GPT-6 Astra) led the implementation. One root session wrote the original code and started six sub-agents: four built the studio core, native desktop, agent vault and chat, and two worked as skeptic reviewers.
- Claude Code running Claude Sonnet 5.5 did fresh, tools-disabled council reviews of v0.2 and v0.3 under correctness, authority and usability lenses, and its findings led to fixes.
- Codex CLI running GPT-6.1 Sol did a separate backend correctness review for the same releases.
- Claude Code with Claude Opus 5.5 made the last change in the original repo, a feature branch commit with tests that hands vault sync to a parent repository.
- A Codex worker (GPT-6 Sol) runs inside the app to propose patches. One reviewed proposal was committed.

The app also routes jobs to models at runtime. These are part of the product, not build tools. They are Gemma4 E4B Heretic on Ollama (the local default), Claude Haiku 4.5, GPT-6.1 Sol and GPT-6 Sol. Qwen3.5 4B Heretic was tested and failed qualification after fabricating status reports and getting stuck in an OpenClaw tool loop.

Codex prepared this portfolio copy, Claude Opus reviewed it independently, and Claude Code orchestrated the export and screened it for leaks, with me directing and approving.

## Architecture

```mermaid
flowchart LR
    Studio["Agent Studio desktop"]
    Dashboard["Browser dashboard"]
    API["axum coordinator<br/>Loopback HTTP"]
    DB[("SQLite<br/>Jobs, events, receipts")]
    Worker["Trusted worker process<br/>on each execution node"]
    Hermes["Hermes Agent<br/>Python adapter"]
    OpenClaw["OpenClaw<br/>JavaScript adapter"]

    Studio -->|"Client credential"| API
    Dashboard -->|"Client credential"| API
    API <--> DB
    Worker <-->|"Claim, heartbeat, finish"| API
    Worker -->|Launches| Hermes
    Worker -->|Launches| OpenClaw
    Hermes -->|"Observer reads"| API
    OpenClaw -->|"Observer reads"| API
```

| Component | Responsibility |
| --- | --- |
| [Coordinator](src/) | Validates role-specific requests, matches jobs to workers and records state and receipts. |
| [Desktop](desktop/) and [dashboard](ui/) | Desktop handles teams, handoffs and internal message review. The dashboard handles queue operations and feedback. |
| [Worker and harness adapters](adapters/) | The trusted worker holds the lease credential. Bounded harness sessions get a separate observer credential for status and job inspection. |

The coordinator listens on loopback. The cross-device pilot used SSH forwarding so both machines could connect to the same service through local endpoints.

## How it works

**A local model exposed a permission mistake.** During the original pilot, a local model reported a fabricated status and created a child job I hadn't requested. The child job was cancelled before it ran. I moved bounded model sessions to observer credentials and enforced the split in the API. An observer can inspect the queue. That credential cannot create, cancel or delegate jobs. The operator retains queue controls and the trusted worker uses its own credential to manage leases. Tool receipts and stored job state give me a way to check the model's claims.

**Desktop messages use a separate review and send.** The desktop shows the exact registered sender and recipient IDs, the related run when present and the full text. Send rechecks and posts the bound payload. The app confirms delivery only after the server receipt matches the payload and digest. There is no automatic resend. A workflow can also emit an internal message through an explicit grant scoped to its run and team. The server validates and receipts that path without opening the desktop review screen. The project has no external messaging connector.

**The queue records what it can prove.** Reusing an idempotency key with edited content is rejected. A worker claims a lease for a specific execution route and stale completions are rejected. The operator can inspect the output and review the handoff before accepting the work.

## Quickstart

The commands below were verified with Rust 1.99 on Windows. Use a C compiler for bundled SQLite. A Windows GNU toolchain needs MinGW-w64 with `gcc` and `dlltool` on `PATH`. If your MinGW-w64 build has no `libgcc_eh` (w64devkit, for example), also run `$env:LIBRARY_PATH = "$(rustc --print sysroot)\lib\rustlib\x86_64-pc-windows-gnu\lib\self-contained"` before building. The native demo needs a graphical desktop. Python 3 is used for the optional process integration check.

From the repo root, open the desktop in read-only fixture mode. It uses bundled synthetic data and needs no coordinator, account or inference service.

```powershell
cargo run --locked --manifest-path desktop/Cargo.toml -- --fixture desktop/tests/fixture.json --page crew --exit-after 12
```

Omit `--exit-after 12` to keep the demo open.

Start a local coordinator in a separate PowerShell terminal.

```powershell
cargo run --locked -- serve --state "$env:TEMP/agent-studio-demo" --port 47891 --ui ui/index.html
```

Open `http://127.0.0.1:47891` and enter the `client` value from the demo state's `tokens.json`. The service generates distinct keys on first start. Keep that file local. To connect the native app, pass `--config` the path to a private JSON file with an `endpoint` of `http://127.0.0.1:47891` and a `token` set to the client key. The coordinator can accept and display jobs immediately. Execution requires a configured worker, or you can run the isolated, no-model integration test below.

![Agent Studio browser dashboard running against a local coordinator with a synthetic queued job](docs/images/dashboard.png)

*Headless browser capture of the actual local dashboard with a synthetic queued job.*

## Tests

```powershell
cargo build --locked
cargo test --locked
cargo build --locked --manifest-path desktop/Cargo.toml
cargo test --locked --manifest-path desktop/Cargo.toml
python tests/integration.py target/debug/hybrid.exe
```

The staging export was built and tested on Windows. The Rust suites passed **46 backend tests** and **11 desktop tests**. The separate Python integration test starts a temporary coordinator and a synthetic worker process. It exercises authorization, idempotency, concurrent claims, cancellation and persistence through a restart. On macOS, the compiled binary path for that test is `target/debug/hybrid`.

## Project status and limitations

This is an integration pilot exported from the committed Hybrid Agent Stack source. The original pilot exercised routes across Windows and macOS. This export was verified locally on Windows with fixtures. Live harness and model inference, a macOS rerun and a sustained reliability test were outside this verification. The coordinator uses a single SQLite database with no replicated failover.

Live execution needs installed harnesses and per-node worker configuration. See the [worker environment example](.env.example) for the observer-only harness setting. The original deployment scripts, credentials, operational vault and production data are omitted. Start with a fresh state directory. Shared multi-agent chat is API-only in this committed export. The desktop offers reviewed internal messages.

## Repo layout

```text
agent-studio/
├── adapters/
│   ├── hermes/
│   └── openclaw/
├── desktop/
│   ├── assets/
│   ├── src/
│   └── tests/
├── docs/
│   ├── contracts/
│   └── images/
├── scripts/             Harness runners and scoped context helpers
├── src/                 Coordinator, SQLite store and worker
├── tests/               Local HTTP, process and regression tests
├── ui/
│   └── index.html
├── Cargo.toml and Cargo.lock
├── LICENSE
├── README.md
├── REFLECTION.md
└── UPSTREAMS.json
```

The [Studio API contract](docs/contracts/studio-v0.2.md), [shared chat contract](docs/contracts/chat-v0.3.md) and [upstream version record](UPSTREAMS.json) cover the original integration interfaces. The adapters are original plugin code written against the Hermes Agent and OpenClaw plugin interfaces. Both upstream projects are MIT licensed and neither is vendored in this repo.
