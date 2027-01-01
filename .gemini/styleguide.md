# Rena Code Review Style Guide (Second-Opinion High-Signal Focus)

This repository (`xdwt-ai/rena`) is the **Apache-2.0 single-node open-source core** of Rena — an AI-Native Ontology Database built in Rust. CodeRabbit provides the primary PR walkthrough and routine checks; focus your comments strictly on **HIGH** and **CRITICAL** issues across these five guardrails. Do not repeat `rustfmt`/`clippy` formatting nitpicks.

## 1. Concurrency, Async & Panic Safety
- Flag lock-order inversions, potential deadlocks, or holding synchronous locks (`std::sync::Mutex`, `RwLock`, `parking_lot`) across `.await` points.
- Flag worker-pool or caller-thread inline execution paths missing `catch_unwind` or panic containment where a panic could poison shared state or hang waiting threads.
- Verify atomic memory orderings, TOCTOU races, and cancellation safety across async request/shutdown paths.

## 2. Open-Core Apache-2.0 Boundary
- This repository is strictly the **single-node open-source core** (unlimited cores, RAM, and graph size).
- Flag pull requests that introduce multi-node consensus, Raft replication, distributed cluster sharding/rebalancing, or commercial license-gate code into this repository.

## 3. Cross-Platform Portability (Linux / macOS / Windows)
- Verify OS-specific syscalls and allocator features are accurately gated with `#[cfg(...)]` (for example, `posix_fadvise` is unavailable on macOS; `tikv-jemallocator` `background_threads` is restricted to Linux; cross-compiling `aarch64-apple-darwin` from `x86_64` macOS requires `JEMALLOC_SYS_WITH_LG_PAGE=14`).
- Check path separators, case-sensitivity assumptions, and cross-filesystem `EXDEV` behavior.

## 4. Security, CI Hygiene & Data Integrity
- Flag SSRF risks, path traversal, auth/ACL/marking RLS bypasses (including existence-oracle leaks instead of `404`), and credential leaks.
- In `.github/workflows/**`, flag `secrets.*` inside job-level `if:`, running untrusted fork code under `pull_request_target`, or overly broad permissions.
- In storage/WAL/backup code (`crates/rena-storage/**`), flag anything that risks silent data loss, non-atomic commits, or breaking `fmt v8` compatibility without explicit migration notes.

## 5. Standards Maturity & Brand Accuracy
- Keep maturity tiers unambiguous: W3C 1.1 REC, `fmt v8` storage, `/v1/*` + `/mcp`, optional Fuseki compatibility, and `rena-wasm` are **Stable**; W3C 1.2 Drafts and Living Ontology (`lo/v1`) are **Experimental** and must be flagged as subject to breaking changes.
- Verify Chinese company brand references use **星动位图** (`Xingdongweitu`).
- Flag bug fixes or behavior changes lacking focused regression tests.
