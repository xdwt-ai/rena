# Contributing to rena

Thank you for your interest in contributing to **rena** (`xdwt-ai/rena`)! This repository contains the **Apache-2.0 single-node open-source core** (W3C RDF 1.2 / SPARQL 1.2 / SHACL 1.2 / OWL engine, Living Ontology kernel, unified HTTP + MCP gateway, backup/PITR, and `rena-plugin/1` SPI).

Community governance, Code of Conduct, and org-wide templates are maintained in [`xdwt-ai/.github`](https://github.com/xdwt-ai/.github).

## Open-Core Contribution Scope

To keep contributor expectations transparent:

- **Welcome in this repository (Apache-2.0)**:
  - W3C RDF 1.1/1.2, SPARQL 1.1/1.2, SHACL 1.1/1.2, OWL EL/QL/RL conformance fixes and optimizations;
  - Single-node storage (`fmt v8`), query optimizer, vectorized executor, WAL recovery, backup/PITR, and HNSW vector indexing;
  - Living Ontology engine, hybrid ODE/discrete dynamics, and epistemic/RLS operators;
  - Unified `/v1/*` API, OpenAPI 3.1, Streamable HTTP `/mcp`, Web UI, Wasm SDK, and `rena-plugin/1` SPI extensions;
  - Documentation, benchmarks, tutorials, and bug reproductions.
- **Outside the scope of this repository (commercial extensions)**:
  - Multi-node consensus / Raft replication, sharded distributed clustering, cross-region federation, online node rebalancing, and commercial licensing are maintained separately outside this open-source core. Please do not submit PRs implementing multi-node consensus inside this repository.

## Design Proposals (RFCs)

For non-trivial changes affecting public HTTP/MCP APIs, SPARQL/SHACL/RDF semantics, on-disk formats, CLI flags, or the `rena-plugin/1` contract, please start with a community proposal under [docs/rfcs/](docs/rfcs/README.md) before opening a large implementation PR.

## Development Workflow (Strict Fork-First)

Both external community contributors **and** organization maintainers submit pull requests from personal forks so `xdwt-ai/rena` keeps only `main` and `release/*` branches.

1. **Fork & clone**:
   - Fork `https://github.com/xdwt-ai/rena` (or the GitCode mirror) into your personal account.
   - Clone your fork, add `upstream`, and branch off `upstream/main`:

```bash
git clone https://github.com/<your-user>/rena.git
cd rena
git remote add upstream https://github.com/xdwt-ai/rena.git
git fetch upstream main
git checkout -b fix/<topic>-<issue> upstream/main
```

   - Branch naming `<type>/<topic>-<issue>` (`feat`/`fix`/`chore`/`docs`/`refactor`/`hotfix`/`exp`) is mandatory for same-repo branches and strongly recommended (non-blocking) for external fork PRs.
   - Conventional PR title `<type>(<scope>): <summary> (#<issue>)`, DCO `Signed-off-by`, and secret scanning are mandatory for **every** PR.
2. **Keep PRs focused**: One logical change per pull request; include unit/integration tests for bug fixes and new behavior.
3. **Push to your fork & open PR**: Push your branch to `origin` (your fork) and open a cross-repository pull request against `xdwt-ai/rena:main` referencing `Closes #<issue>`.
4. **Verify locally before submitting**:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude rena-wasm --all-targets -- -D warnings
cargo test --workspace --exclude rena-wasm --no-fail-fast
python3 scripts/doc-smoke/links.py
```

5. **Sign off commits (DCO)**: Every commit must include a Developer Certificate of Origin sign-off (`git commit -s`):

```text
Signed-off-by: Your Name <you@example.com>
```

6. **License**: By contributing, you agree that your contributions will be licensed under the **Apache License, Version 2.0**.

## Reporting Issues & Security Vulnerabilities

- General bugs and feature requests: open an issue on GitHub with reproduction steps, Rust version, OS/arch, and minimal RDF/SPARQL input.
- Security vulnerabilities: **do not** open a public issue — please follow [SECURITY.md](SECURITY.md).
