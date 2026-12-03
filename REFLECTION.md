# Reflection

## Why I built it

I was switching between a Windows laptop and an M1 Mac mini, and between Hermes Agent and OpenClaw, with no single place to see what was queued, what actually ran, and who needed to review it. I wanted both harnesses as peers on one durable job contract without either owning the system, and I wanted local models to have context without operator authority. I also asked for a native desktop app, editable teams, model-agnostic roles, and a shared operational vault. Because thermal checks kept laptop GPU routes disabled, both local harnesses run inference on the Mac mini.

## What went wrong and what I did

During testing, `Qwen3.5 4B Heretic` fabricated status updates, looped in OpenClaw (making 13 calls when asked for one and timing out after about 180 seconds), and spawned an unrequested child job because bounded sessions held job-creation credentials. We cancelled the child job before it ran, moved workers to API-enforced read-only observer credentials (no create, cancel, or delegate), kept Qwen marked failed qualification, and made `Gemma4 E4B Heretic` the local default.

Fluent answers also proved unreliable. Models could claim success on unfinished Hermes turns, so a verdict wrapper now reads Hermes's native completion fields and exits nonzero unless a turn finishes cleanly. I inspect persisted job rows and receipts instead of trusting model prose.

In the self-improvement pipeline, the local improver invented an edit anchor, and exact-match validation rejected it. A Codex patch fixed the bug, passed regression and screenshot checks, and stored its patch SHA-256 and review hash while keeping the failed job marked failed. Candidates build in detached worktrees, cannot touch the evaluator, budget, credentials, or service definitions, cap at two jobs per 24 hours with no paid fallback, and never auto-deploy.

AI reviews needed checks too. When tools-disabled Claude council reviews and a Codex backend review flagged issues, a skeptic checked each claim against source: a Windows path-alias bypass and a 49-tool skill-union flaw gained eight new regression tests, while refuted claims got no speculative edits.

## How I keep AI-written code honest

Codex (`GPT-6 Astra`) led the build (one root session and six sub-agents: four builders and two skeptics). Claude Sonnet 5.5 ran council reviews, `GPT-6.1 Sol` reviewed the backend, Claude Opus 5.5 made the last original-repo commit on an undeployed branch, and an in-app Codex worker (`GPT-6 Sol`) proposes patches. Codex prepared this export, Claude Opus reviewed it, and Claude Code leak-screened it. Internal sends bind to exact IDs and a canonical payload hash, with no automatic replay on uncertain results. This export passed 46 backend tests and 11 desktop tests on Rust 1.99.

I study business information systems, have no computer science degree, and am not deeply technical. I can read Rust code, inspect job schemas, and sketch state transitions in UML, while AI tools wrote most of this project without me writing or reviewing every line by hand.

## What I'd do differently

Because the computer-use tool did not authorize Agent Studio, window captures (1440 by 960 and 800 by 560) and render tests stood in for mouse and keyboard testing. Claude on the Mac was logged out on 2 November 2026 (unverified after v0.3), and the coordinator still relies on one SQLite database with no failover.

## Skills applied

Codex wrote most of the code under my direction, and Claude Code reviewed it and made one later change. The README section "How I build with AI" lists which tool did what.

- I used Rust, Tokio and axum to build the coordinator and HTTP API, and SQLite to persist jobs, leases, events and review receipts.
- I integrated Hermes Agent and OpenClaw through Python and JavaScript adapters, keeping job routing and provider selection explicit.
- I used eframe and egui to build a native Rust interface for team definitions, workflow review and internal messaging.
- I used role-specific credentials, idempotency keys and SHA-256 payload digests to bind API authority and review to specific operations.
- I tested concurrent claims, role boundaries, restart persistence and exact request and receipt handling with temporary databases and loopback fixtures.
