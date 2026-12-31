# Changelog

All notable changes to the open-source `rena` project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Planned
- Complete storage/backup decoupling so single-node builds and `RNBK` v2 backups require zero distributed-consensus dependencies.
- Remove deprecated `causal/v1` compatibility endpoints in `v0.13.0` (superseded by `lo/v1`).
- Reduce long-literal disk footprint and optimize selective string-heavy analytical queries (e.g., BSBM `BI2`, `E5`).

## [0.12.1] - 2026-12-31

### Added
- **New brand identity (Concept C)**: Added transparent vector SVG (`docs/user-guide/assets/logo.svg`) and crisp 512×512 RGBA PNG (`docs/user-guide/assets/logo.png`, synced to `/ui` `rena-logo.png`) — a Xingke-sibling faceted geometric `R` with warm amber `#E7AD50` nucleus.
- **Bilingual architecture infographics & positioning**: Bundled Chinese and English `AI-Native Ontology Database` architecture infographics (`rena-product-infographic.png`, `rena-product-infographic-en.png`) and added an explicit **Living Ontology vs. Palantir-style Operational Ontology** mapping section across both READMEs (preserving W3C 1.1 Stable vs. W3C 1.2 / `lo/v1` Experimental boundaries).
- **Full macOS prebuilt releases**: Restored native `aarch64-apple-darwin` (Apple Silicon) and `x86_64-apple-darwin` (Intel) release artifacts alongside Linux, Windows, and `rena-wasm`.
- **Strict Fork-First PR governance**: Updated `CONTRIBUTING.md` and `.github/workflows/governance-pr-check.yml` so both external contributors and maintainers submit via personal forks (relaxing strict branch-name regex for external forks while keeping Conventional PR titles, DCO `Signed-off-by`, and Secret Guard mandatory).

### Security
- **`CVE-2026-114134` / `GHSA-cg8m-r9f2-5wm2`**: Removed obsolete pre-`WP-P3-3` PySD requirement snapshots (`tools/rena-sd/requirements.txt` and `requirements-verified-py313.txt`, which pinned `black==26.5.1`) from the zero-dependency pure-stdlib `rena-sd` bridge.

### Fixed
- **macOS compilation (`rena-storage`)**: Gated Linux/Android/FreeBSD-only `libc::posix_fadvise` / `POSIX_FADV_DONTNEED` calls in `cold/page_hint.rs` so macOS targets compile cleanly (keeping POSIX `madvise` intact).
- **macOS allocator init (`rena`)**: Restricted `tikv-jemallocator`'s `background_threads` feature to `target_os = "linux"`, using `default-features = false` on macOS/other Unix targets to avoid silent runtime allocator degradation.
- **GitHub Actions release runner**: Migrated Apple Silicon build job from retired `macos-14` to `macos-15`.
- **Concurrency hardening (`rena-sparql`)**: Included `MorselPool::run_wave` caller-thread inline and single-thread fallback `catch_unwind` panic isolation (previously merged into `main` ahead of the `v0.12.0` tag).

## [0.12.0] - 2026-12-29

> **Stability Notice (Stable vs. Experimental)**
> - **Production-Ready (Stable)**: W3C Recommendation standards (`RDF 1.1`, `SPARQL 1.1` Query/Update/Protocol/GSP/Service Description/Federated `SERVICE`, `SHACL 1.0/1.1`, `OWL 2 EL/QL/RL`, `JSON-LD 1.1`, `RDF-Canon 1.0`), `fmt v8` tiered storage, CBO + SIMD morsel + WCOJ execution, MVCC + WAL group commit, online backup & PITR, Argon2id Basic Auth / ACL / TLS / rate limiting, HNSW vector kNN, unified `/v1/*` + OpenAPI 3.1 + `/mcp` gateway, optional Fuseki compatibility (`--compat-fuseki=false`), Web UI `/ui`, and `rena-wasm`.
> - **Experimental (Use with Caution — Subject to Breaking Changes)**:
>   - **W3C 1.2 Draft Family** (`RDF 1.2` CRD/WD, `SPARQL 1.2` WD, `SHACL 1.2` WD, `SPARQL 1.2 RL` WD — aligned to W3C `2026-11-28` drafts; not yet finalized W3C Recommendations and syntax/semantics may change incompatibly).
>   - **Living Ontology L1/L2** (`lo/v1`, hybrid ODE/discrete evolution, `rmeta.ttl` v2, mandatory marking RLS, sparse ledger & schema epochs — APIs and schemas are actively evolving).
> - **Release Artifacts**: Cross-platform single-node binaries (`linux x86_64/aarch64`, `macos arm64/x86_64`, `windows x86_64`), the `rena-wasm` (`wasm32-unknown-unknown`) Node.js/Web SDK bundle, and `SHA256SUMS.txt` are published via GitHub Releases; official container images are published exclusively to `quay.io/xingdongweitu/rena`.

### Added
- **Living Ontology L2 evolution kernel**: Unified `lo/v1` and world-engine execution paths via `rena-lo-evolve`, adding `/solvers` and `/evolve` with super-dense discrete/continuous hybrid clocks, RK4/RK45 integration, and CAS idempotency.
- **Mandatory Marking row-level security**: Non-transitive marking enforcement across HTTP, MCP, and Fuseki-compatible endpoints (`/admin/markings`, `--auth-markings`, `X-Rena-Principal-Markings`) with default-deny and oracle-free `404` responses.
- **Bottleneck diagnostics & read-only explorer protocol**: Added deterministic MUS / dominator-cut diagnostics (`/bottleneck`) and sandboxed external simulation interface (`/explorer:simulate`).
- **Persistent sparse ledger & schema epochs**: Added `rena-lo-ledger` with `/ledger*` residual reconciliation and non-retroactive `SchemaEpoch N+1` evolution (`/proposals/epoch*`).
- **Cold block cache tuning**: Upgraded `ColdBlockCache` to a 2-bit priority CLOCK eviction policy with bounded two-hit admission, improving cold-cache WatDiv/BSBM 100M latency and throughput.

### Changed
- **Domain-neutral Living Ontology vocabulary (Breaking)**: Streamlined `rmeta.ttl` v2 to 36 core meta-terms and 4 meta-shapes (`dormancyWindow` renamed to `stalenessWindow`). Domain-specific narrative extensions were decoupled from the core engine.
- **Deprecated `causal/v1` endpoints**: Added RFC 8594 `Deprecation: true` and `Sunset: v0.13.0` headers on `/v1/api/causal/v1/*`.
- **Streamlined MCP surface**: Consolidated Living Ontology MCP tools to 14 domain-neutral `lo_*` operations.

### Removed
- **Breaking**: Removed `POST /lo/retcon` (now returns `404`) and the `lo_retcon` MCP tool. Use `/lo/commit` with `reclassify_assertions_to_belief` or standard SPARQL 1.2 reifiers with `rmeta:validUntil`.
- **Breaking**: Removed 8 domain-coupled `rmeta:*` terms (returning `422` when submitted).

### Fixed
- Fixed cross-filesystem `EXDEV` handling in `bulk-load v8` when `--temp-dir` resides on a separate mount.
- Eliminated `policy_cache` contention on non-LO datasets.

## [0.11.0] - 2026-12-25

### Added
- **Living Ontology L1 foundation**: Introduced `rena-lo-spi`, `rena-lo-ops`, `rena-lo-engine`, `rena-lo-verify`, and `rena-plugin-lo` with `/lo/*` REST APIs, MCP tooling, sparse ensemble ledgers, and online verification.
- **Tiered `fmt v8` storage & vectorized engine**: Added 64-bit order-preserving inline `TermId` encoding, lazy decoding, unified CBO sketches (MCV/histograms), 1024-row SIMD morsel execution, WAL group commit, cold/hot page tiering, and `--memory-budget-mb` budget control.
- **Offline `bulk-load v8`**: Added bounded-memory parallel bulk loading with streaming hash deduplication and `--temp-dir` support.
- **Single-`v1` dataset gateway routes**: Standardized `/v1/datasets/{dataset}/{group}/*` shortcut routes projected in OpenAPI 3.1.
- **Performance global allocators**: Enabled `tikv-jemallocator` on Linux/Unix and `mimalloc` on Windows by default in the `rena` binary (opt out via `--no-default-features`).

### Changed
- Storage upgraded to `fmt v8`. Existing `v4`/`v5`/`v6`/`v7` data directories require offline read-only migration via `rena migrate --from <old> --to <new>` while writes are stopped.

### Fixed
- Fixed HTTP/1.1 keep-alive short-body handling and mixed-layout directory migration.
- Fixed CBO DP planning for `:ledger` patterns, named-graph vector filtering, and statistics cache throttling.
- Fixed WatDiv `WD_C2` bushy-plan degeneration and memory accounting.

## [0.10.6] - 2026-12-10

### Added
- Open-predicate raw `TermId` probes and direct-mapped predicate caching for lower-allocation graph scans.
- 64-way cache-line-aligned `NodeStore` and decode memo sharding for high-concurrency read scaling.

### Changed
- Switched page reads to lock-free `page_count` atomics and positional file reads (`read_exact_at`) to move CRC verification outside critical sections.

### Fixed
- Improved `VALUES + UNION + LIMIT` planning with iterative bound-variable propagation, streaming early-stop, and hash-join/inverted-`MINUS` paths.

## [0.10.5] - 2026-12-10

### Added
- Rule reordering optimizations for SPARQL 1.2 RL and performance baseline regression checks.

### Fixed
- Fixed HNSW overwrite visibility to eliminate stale reads after vector updates.
- Enforced fail-closed static principal discovery checks.

## [0.10.4] - 2026-11-28

### Added
- Dynamic OpenAPI 3.1.0 specification at `GET /v1/openapi.json`.
- `rena init` command for bootstrapping starter datasets.
- Native RK4/RK45 hybrid dynamics engine and offline pure-Python XMILE 1.0 bridge (`tools/rena-sd`).
- Expanded plugin gateway (`rena-plugin/1`), Streamable HTTP `/mcp` integration, and interactive `/ui` workbench.

### Changed
- Standardized W3C RDF 1.2, SPARQL 1.2, SHACL 1.2, and SPARQL 1.2 RL conformance baselines.

### Removed
- Retired the external Python PySD runtime and legacy `/dataset/{ds}/sd/*` routes in favor of native Rust ODE integration.

[Unreleased]: https://github.com/xdwt-ai/rena/compare/v0.12.1...HEAD
[0.12.1]: https://github.com/xdwt-ai/rena/releases/tag/v0.12.1
[0.12.0]: https://github.com/xdwt-ai/rena/releases/tag/v0.12.0
[0.11.0]: https://github.com/xdwt-ai/rena/releases/tag/v0.11.0
[0.10.6]: https://github.com/xdwt-ai/rena/releases/tag/v0.10.6
[0.10.5]: https://github.com/xdwt-ai/rena/releases/tag/v0.10.5
[0.10.4]: https://github.com/xdwt-ai/rena/releases/tag/v0.10.4
