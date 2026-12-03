# Reflection

## Skills applied

Codex wrote most of the code under my direction, and Claude Code reviewed it and made one later change. The README section "How I build with AI" lists which tool did what.

- I used Rust, Tokio and axum to build the coordinator and HTTP API, and SQLite to persist jobs, leases, events and review receipts.
- I integrated Hermes Agent and OpenClaw through Python and JavaScript adapters, keeping job routing and provider selection explicit.
- I used eframe and egui to build a native Rust interface for team definitions, workflow review and internal messaging.
- I used role-specific credentials, idempotency keys and SHA-256 payload digests to bind API authority and review to specific operations.
- I tested concurrent claims, role boundaries, restart persistence and exact request and receipt handling with temporary databases and loopback fixtures.

## What I learned

- I initially let bounded model sessions use a credential that could create jobs. A model returned a made-up status and created a child job I hadn't asked for. The job was cancelled before it ran. I moved model sessions onto observer credentials enforced by the API.
- A well-written answer can still be wrong about what ran. I learned to check tool receipts and persisted job state before treating a model's report as evidence.
- A failed connection after a request leaves the outcome uncertain. Preserving the original payload and its key gives an operator something concrete to check before a retry.
- Using two execution nodes exposed the value of durable job state and named routes. It also made it clear that a single coordinator is a dependency I would have to address before broader use.

## Real-world use and career relevance

I see the same problem in AI-enabled internal tools and compliance automation. A team needs to know who authorized an action, what the system attempted and which evidence supports the result. This project let me turn least privilege and review requirements into controls I could test in code. That is the kind of work I want to do in AI governance, secure agent deployment and internal automation.
