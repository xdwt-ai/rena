<div align="center">

<img src="docs/user-guide/assets/logo.svg" alt="rena" width="120">

# rena

**English** | **[简体中文](README.zh-CN.md)**

**AI-Native Ontology Database — Make Knowledge Computable, Make AI Grounded.**

*Rust-native W3C graph engine & Open-Source Living Ontology · Single-Node Unlimited Cores · Apache-2.0*

[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Container](https://img.shields.io/badge/container-quay.io%2Fxingdongweitu%2Frena-3f7fba.svg)](https://quay.io/repository/xingdongweitu/rena)
[![Rust](https://img.shields.io/badge/rust-1.96-orange.svg)](https://www.rust-lang.org/)
[![SPARQL 1.1](https://img.shields.io/badge/W3C%20SPARQL%201.1-527%2F531%20raw%20(REC)-brightgreen.svg)](docs/user-guide/standards.md)
[![SPARQL 1.2](https://img.shields.io/badge/W3C%20SPARQL%201.2%20(Experimental)-251%2F251%20raw-yellow.svg)](docs/user-guide/standards.md)
[![SHACL 1.2](https://img.shields.io/badge/W3C%20SHACL%201.2%20(Experimental)-605%2F605%20raw-yellow.svg)](docs/user-guide/standards.md)
[![RDF 1.2](https://img.shields.io/badge/W3C%20RDF%201.2%20(Experimental)-351%2F351%20raw-yellow.svg)](docs/user-guide/standards.md)

[Stability Notice](#stability-notice) · [Living Ontology](#what-is-living-ontology-open-source-palantir-style-operational-ontology) · [Key Features](#key-features) · [Performance Benchmarks](#performance-benchmarks) · [Feature Comparison](#feature-comparison) · [Quick Start](#quick-start) · [Tutorials & Docs](#tutorials-and-documentation) · [Showcase](#ecosystem-and-production-showcase)

</div>

---

**rena** (`xdwt-ai/rena`) is an open-source, single-binary graph database and Living Ontology engine written in Rust. It delivers full W3C RDF/SPARQL/SHACL/OWL reasoning, tiered `fmt v8` persistent storage built for 100M+ triples, cost-based vectorized SIMD execution, a unified HTTP + OpenAPI 3.1 + Streamable HTTP MCP gateway, an optional Apache Jena / Fuseki protocol compatibility layer, and an embedded WebAssembly SDK (`rena-wasm`) — all under the **Apache-2.0** license with **no CPU core, RAM, or graph-size caps on single-node deployments**.

> **Official Open-Source Container Registry**: [`quay.io/xingdongweitu/rena`](https://quay.io/repository/xingdongweitu/rena) (Apache-2.0 single-node image only).  
> **Mirrors**: Primary repository on [GitHub (`xdwt-ai/rena`)](https://github.com/xdwt-ai/rena) · Mirror organization on [GitCode (`xdwt-ai`)](https://gitcode.com/xdwt-ai).

<p align="center">
  <img src="docs/user-guide/assets/rena-product-infographic-en.png" alt="Rena — AI-Native Ontology Database Architecture" width="96%">
</p>

---

## Stability Notice

> **Please distinguish Production-Ready (Stable) capabilities from Experimental features before adopting `rena` in production.**

| Maturity Tier | Capabilities | Guidance |
| --- | --- | --- |
| **Production-Ready (Stable)** | W3C REC standards (**RDF 1.1**, **SPARQL 1.1** Query/Update/Protocol/GSP/SD/Federated `SERVICE`, **SHACL 1.0/1.1**, **OWL 2 EL/QL/RL**, **JSON-LD 1.1**, **RDF-Canon 1.0**); `fmt v8` tiered cold/hot storage, CBO, 1024-row SIMD morsel & WCOJ; MVCC + WAL group commit + online backup/PITR; Argon2id Basic Auth / per-dataset ACL / TLS / rate limiting; HNSW vector kNN; Kafka `exactly-once` ingestion (`--features kafka`); WebSocket neighborhood stream; unified `/v1/*` + OpenAPI 3.1 + `/mcp`; optional Fuseki compatibility (`--compat-fuseki=false`); Web UI `/ui`; `rena-wasm` SDK. | Recommended for production single-node workloads. |
| **Experimental (Caution)** | **1. W3C 1.2 Draft Family** — RDF 1.2 (CRD/WD), SPARQL 1.2 (WD), SHACL 1.2 (WD), SPARQL 1.2 RL (WD), aligned to W3C `2026-11-28` drafts.<br>**2. Living Ontology (`lo/v1` / ON-HDS)** — hybrid ODE/discrete dynamics, epistemic views, `rmeta.ttl` v2, mandatory marking RLS, sparse ledger & schema epochs. | **Not finalized — use with caution in production.** W3C 1.2 specs have not reached Recommendation (REC), and Living Ontology APIs/vocabularies are actively evolving. Both may undergo **breaking changes** in upcoming releases. Use W3C 1.1 interfaces where strict long-term stability is required. |

---

## What Is Living Ontology? (Open-Source Palantir-Style Operational Ontology)

Most graph databases store passive triples or property edges. **Living Ontology (`lo/v1` / ON-HDS)** is an **open-source, W3C-standard-native realization of a Palantir-style operational ontology** — turning semantic knowledge into a live, governed, computable world model for **AI Agents, GraphRAG, and operational decision apps**, inside a single Apache-2.0 Rust binary with **zero proprietary lock-in**.

| Operational Ontology Concept | Palantir Foundry Ontology (Proprietary) | `rena` Living Ontology (Apache-2.0 Open-Source · W3C-Native) |
| --- | --- | --- |
| **Objects, Links & Semantics** | Proprietary object & link schema | **Open W3C standards**: `RDF 1.1` / `OWL 2` *(Stable)* + `RDF 1.2` / `SPARQL 1.2` *(Experimental)* — portable and vendor-neutral |
| **Actions & Governed Writes** | Approval-gated Action mutations | **SHACL validation** + atomic transactional `/commit` & **Draft → Proposal → Approval** governance |
| **Functions & What-If Simulation** | Proprietary compute / scenario pipelines | **SPARQL + Rule reasoning + native hybrid RK4/RK45 ODE dynamics** (`/evolve`, `/explorer:simulate`) *(Experimental)* |
| **Security & Markings** | Fine-grained enterprise Markings | **Mandatory Marking row-level security (RLS)** with default-deny & oracle-free `404` *(Experimental)* |
| **AI Agent Integration** | AIP internal tool bindings | **Process-level Streamable HTTP `/mcp`**, 14 domain-neutral `lo_*` & OAG tools + **HNSW vector kNN** |

> *Maturity reminder*: Core W3C 1.1 storage, query, SHACL/OWL, and `/v1/*` + `/mcp` gateway features are **Production-Ready (Stable)**. W3C 1.2 Drafts and Living Ontology (`lo/v1`) APIs/vocabularies are **Experimental** and may evolve incompatibly before stabilization.

---

## Key Features

- **Single self-contained binary (`rena`)**: Bundles `serve`, `load`, `bulk-load`, `migrate`, `restore`, `init`, and `help` into one executable with bounded-memory parallel `bulk-load`, read-only `v4/v5/v6/v7 → v8` migration, and no external runtime dependencies.
- **Unified API & MCP gateway (`rena-apiserver`)**: Implements `rena-api/1` with `/v1/health`, `/v1/plugins`, dynamic OpenAPI 3.1.0 (`/v1/openapi.json`), `/v1/datasets` lifecycle CRUD + `compact` + `backup`, shortcut routes `/v1/datasets/{dataset}/{group}/*`, and a process-level Streamable HTTP **`/mcp`** server (`rmcp 3.12.0`) with three-tier principal credential clamping.
- **Pluggable architecture (`rena-plugin/1`)**: Cleanly registers `Capability`, `Extension`, and `Compat` plugins. Apache Jena / Fuseki compatibility mounts by default as `rena.compat.fuseki` and can be removed at startup with `--compat-fuseki=false` or `--disable-plugin <ID>`.
- **Storage engineered for 100M+ triples (`fmt v8`)**: 64-bit order-preserving inline `TermId` encoding, lazy decoding, cold/hot page tiering with 2-bit priority CLOCK block cache, MCV/histogram CBO sketches, 1024-row vectorized SIMD morsel execution, WAL group commit, crash recovery, and unified `--memory-budget-mb` budgeting (`tikv-jemallocator` on Linux/Unix, `mimalloc` on Windows).
- **W3C conformance first**:
  - *Stable (REC)*: SPARQL 1.1 `527/531` raw (`99.2%`, `100.0%` adjusted), SHACL 1.1 `120/120`, RDF 1.1 full 7-suite gate, OWL 2 EL/QL/RL with provenance & DRed cascading delete, JSON-LD 1.1, RDF-Canon 1.0.
  - *Experimental (W3C 1.2 Drafts, `2026-11-28`)*: RDF 1.2 `351/351` + `rdf-semantics` `29/29`, SPARQL 1.2 `251/251`, SHACL 1.2 `605/605` (incl. Inference Rules), SPARQL 1.2 RL `367/367`.
- **Living Ontology kernel *(Experimental)***: Native world state, Belnap 4-value epistemic views (world truth vs. holder belief), deterministic RK4/RK45 ODE + discrete hybrid dynamics, mandatory marking row-level security, sparse ledger reconciliation, bottleneck MUS diagnostics, and non-retroactive schema epochs.
- **Operations, security & embedded SDK**: Online backup & point-in-time recovery (PITR), Argon2id Basic Auth, per-dataset ACLs, pure-Rust TLS (`rustls` + `ring`), allowlist-gated SSRF protection, rate limiting, HNSW approximate/exact vector kNN, WebSocket neighborhood streaming, optional Kafka `exactly-once` ingestion (`--features kafka`), interactive `/ui` console, and ~2 MB in-process **`rena-wasm`** SDK (Node.js & Web ESM).

---

## Performance Benchmarks

> Cross-engine **100M-triple** benchmarks measured on native **`aarch64` (16 vCPU, 25.0 GiB cgroup v1, 0 Swap, cold page cache `mincore()=0.0%`, default settings)**, comparing **`rena v0.12.0`** (full transactional read-write + MVCC engine) side-by-side against **5 engines**: **QLever `v0.7.0`** (static read-only), **Virtuoso `7.2.17`**, **Oxigraph `0.5.14`**, **Apache Jena Fuseki `6.4.0` (TDB2)**, and **Neo4j CE `5.26.0`** (LPG/Cypher).

| 1. 100M Bulk-Load Throughput | 2. 100M On-Disk Index Footprint |
| --- | --- |
| ![100M Bulk-Load Throughput](docs/user-guide/assets/perf-100m-load-tps.svg) | ![100M On-Disk Index Footprint](docs/user-guide/assets/perf-100m-disk.svg) |
| 3. 100M Peak Memory RSS | 4. WatDiv 100M Complex Queries |
| ![100M Peak Memory RSS](docs/user-guide/assets/perf-100m-memory.svg) | ![WatDiv 100M Complex Queries](docs/user-guide/assets/perf-watdiv-100m-complex.svg) |
| 5. BSBM 100M Six-Engine Query Overview | 6. 100M Geometric Mean Query Speedup |
| ![BSBM 100M Six-Engine Query Overview](docs/user-guide/assets/perf-bsbm-100m-queries.svg) | ![100M Geometric Mean Query Speedup](docs/user-guide/assets/perf-100m-geomean-speedup.svg) |
| 7. Rena Generational Evolution | 8. 1M Load, Concurrent OLTP & Wasm |
| ![Rena Generational Evolution](docs/user-guide/assets/perf-rena-evolution.svg) | ![1M Load, Concurrent OLTP & Wasm](docs/user-guide/assets/perf-1m-oltp-embedded.svg) |

| Dimension | `rena v0.12.0` (RW + MVCC) | Peer Comparison Highlights | Takeaway |
| --- | --- | --- | --- |
| **WatDiv 100M disk** | **`2,355.7 MiB`** | QLever `2,990.7` / Virtuoso `3,970.0` / Oxigraph `9,706.9` | **Smallest footprint** (`21.2%` smaller than read-only QLever) |
| **BSBM 100M bulk-load** | **`152.7s` (`655k t/s`)** | QLever `181.5s` / Virtuoso `139.7s` / Oxigraph `311.4s` / Fuseki `2,991.4s` | **`1.19×` faster than QLever**, `4.62×` lower Load RSS |
| **WatDiv 100M complex** | **`F3 3.24 / C1 16.36 / C2 27.73 / C3 2,706 ms`** | QLever `9.88 / 24.24 / 71.79 / 10,014` · Virtuoso `10.38 / 53.41 / 72.37 / 10,883*` | **Leads all 4 queries** (`3.10×` geomean vs QLever, `2.73×` vs Virtuoso, `21.67×` vs Oxigraph) |
| **BSBM 100M queries** | **`BI1 2.25ms / E5 33.53ms / BI2 59.84ms`** | Neo4j `BI1 13,198ms` · Virtuoso `54.7ms` · Fuseki `E5/BI1 503` | **`12/12` vs Neo4j (`12.31×`)**, `11/12` vs Oxigraph, `10/10` vs Fuseki, `8/12` vs QLever & Virtuoso |
| **1M concurrent OLTP** | **`7,682.4 ok_rps` (`0` errors, `517.8 MiB`)** | 90/10 read-write concurrent stress; `J1=35.8ms` · `SRL=4.47ms` | Strong concurrency & low RSS |
| **Known areas to improve** | BSBM long-literal disk `6.76 GiB` / `BI2 59.84ms` / `E5 33.53ms` | Read-only QLever: `3.60 GiB` / `1.40ms` / `4.38ms` | Disclosed openly & tracked for future optimization |

*Note: All charts are generated from the machine-readable `v0.12.0` anchor (`aarch64`). Neo4j uses Cypher rather than SPARQL and is included on graph-workload dimensions only.*

---

## Feature Comparison

> Comparison baselines: QLever `v0.7.0` (static read-only), Virtuoso `7.2.17` OSS, Apache Jena/Fuseki `6.4.0`, Neo4j CE `5.26`, Oxigraph `0.5.14`, and **`rena v0.12.0` (Apache-2.0 single-node OSS)**. Legend: `✔` = native; `◐` = partial / plugin / commercial; `✘` = not supported.

| Capability | `rena` (OSS) | QLever (RO) | Virtuoso | Jena/Fuseki | Neo4j | Oxigraph |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| SPARQL 1.1 Query/Update (REC, federated `SERVICE`, WCOJ) | ✔ | ◐ RO | ✔ | ✔ | ✘ | ✔ |
| RDF 1.1 / JSON-LD 1.1 / RDF-Canon 1.0 (REC) | ✔ | ✔ | ◐ | ✔ | ✘ | ✔ |
| SHACL 1.1 validation (REC) | ✔ `120/120` | ✘ | ✘ | ✔ | ✘ | ✘ |
| OWL 2 EL / QL / RL reasoning (provenance + DRed) | ✔ | ✘ | ◐ | ✔ RL | ✘ | ✘ |
| SPARQL 1.2 Draft *(Experimental)* | ✔ `251/251` | ◐ | ✘ | ◐ | ✘ | ◐ |
| SHACL 1.2 Draft incl. Rules *(Experimental)* | ✔ `605/605` | ✘ | ✘ | ✘ | ✘ | ✘ |
| RDF 1.2 Draft syntax & semantics *(Experimental)* | ✔ `351/351` | ◐ | ✘ | ◐ | ✘ | ◐ |
| Living Ontology / ON-HDS *(Experimental)* | ✔ | ✘ | ✘ | ✘ | ✘ | ✘ |
| Unified GVR gateway (`/v1/*` + OpenAPI 3.1) | ✔ | ✘ | ✘ | ✘ | ✘ | ✘ |
| Process-level Streamable HTTP MCP (`/mcp`) | ✔ | ✘ | ✘ | ✘ | ✘ | ✘ |
| Pluggable compatibility layer (`rena-plugin/1`) | ✔ | ✘ | ◐ | ◐ Java | ◐ JVM | ✘ |
| Online backup & point-in-time recovery (PITR) | ✔ | ✘ | ✔ | ◐ | ◐ Enterprise | ✘ |
| Kafka streaming ingestion (`exactly-once`, optional) | ✔ | ✘ | ✘ | ✘ | ◐ Ecosystem | ✘ |
| Vector kNN (HNSW approximate + exact) | ✔ | ✘ | ✘ | ✘ | ✔ | ✘ |
| Auth (Argon2id) / per-dataset ACL / TLS / rate limit | ✔ | ✘ | ◐ | ◐ | ◐ Enterprise | ✘ |
| Embedded in-process SDK | ✔ Wasm ~2 MB | ✘ | ✘ | ✔ JVM | ✘ | ✔ |
| Single-binary deployment | ✔ | ✔ | ✘ | ✘ | ✘ | ✔ |
| Web management console | ✔ `/ui` | ◐ | ✔ | ◐ | ✔ | ✘ |
| **Multi-node distributed HA clustering (Raft)** | **◐ Enterprise** | ✘ | ◐ Commercial | ✘ | ◐ Enterprise | ✘ |

*Open-Core scope*: `xdwt-ai/rena` delivers the complete Apache-2.0 **single-node** database with **no CPU, RAM, or graph-size caps**. Multi-node Raft consensus, sharded clustering, cross-region federation, online rebalancing, and enterprise licensing are distributed separately in commercial packages.

---

## Quick Start

### Option 1: Prebuilt Cross-Platform Binaries & Wasm SDK

Download prebuilt archives and `SHA256SUMS.txt` from [**GitHub Releases**](https://github.com/xdwt-ai/rena/releases):
- Linux: `x86_64-unknown-linux-gnu` · `aarch64-unknown-linux-gnu`
- macOS: `aarch64-apple-darwin` (Apple Silicon) · `x86_64-apple-darwin` (Intel)
- Windows: `x86_64-pc-windows-msvc`
- WebAssembly SDK: `rena-wasm-<tag>-wasm32-unknown-unknown.tar.gz` (Node.js + Web ESM)

```bash
tar -xzf rena-v0.12.1-x86_64-unknown-linux-gnu.tar.gz
./rena serve --storage disk --dir ./rena-data --port 3080
```

### Option 2: Docker (Official OSS Image)

```bash
docker run -d --name rena \
  -p 3080:3045 \
  -v rena-data:/data \
  quay.io/xingdongweitu/rena:0.12.1
```

### Option 3: Build from Source

```bash
git clone https://github.com/xdwt-ai/rena.git && cd rena
cargo build --release -p rena
./target/release/rena serve --storage disk --dir ./rena-data --port 3080
# Disable Fuseki compatibility layer to expose only /v1/* and /mcp:
# ./target/release/rena serve --storage disk --dir ./rena-data --port 3080 --compat-fuseki=false
```

### Verify Endpoints

```bash
curl -s http://127.0.0.1:3080/v1/health
curl -s http://127.0.0.1:3080/v1/plugins
curl -s http://127.0.0.1:3080/v1/openapi.json

# Create a dataset and query via SPARQL (Fuseki-compatible router)
curl -s -X POST http://127.0.0.1:3080/v1/datasets \
  -H "Content-Type: application/json" -d '{"name":"demo"}'
curl -X PUT "http://127.0.0.1:3080/dataset/demo/data?graph=http://example.org/people" \
  -H "Content-Type: text/turtle" \
  --data-binary 'PREFIX : <http://example.org/>
:alice :knows :bob ; :name "Alice" .'
curl -s http://127.0.0.1:3080/dataset/demo/sparql \
  -H "Content-Type: application/sparql-query" \
  --data-binary 'SELECT ?name WHERE { GRAPH ?g { ?p <http://example.org/name> ?name } }'
```

Open **http://127.0.0.1:3080/ui** for the built-in management console, query editor, graph explorer, SHACL validator, and Living Ontology workbench.

---

## Architecture and Migration from Jena/Fuseki

- **Workspace architecture**: Layered pure-Rust crates covering RDF/SPARQL/SHACL/OWL cores, `fmt v8` storage (`cluster_core` SPI separated from proprietary consensus), `rena-apiserver` (`/v1/*` + `/mcp`), `rena-fuseki` compatibility plugin, Living Ontology crates, and `rena-wasm`. See **[docs/architecture/README.md](docs/architecture/README.md)**.
- **Migrating from Apache Jena / Fuseki**: `rena serve` mounts `rena.compat.fuseki` by default — existing SPARQL Query/Update/GSP clients can switch their base URL with minimal or zero changes. Storage format upgrades (`v4/v5/v6/v7 → v8`) require offline read-only migration via `rena migrate --from <old> --to <new>` while writes are stopped. See **[Deployment Guide](docs/user-guide/deployment.md)**.

---

## Ecosystem and Production Showcase

`rena` is built and maintained in the open by **[Xingdongweitu (星动位图)](https://www.xingdongweitu.com)** and powers real-world production systems:

- **[TianQuan (天权)](https://tianquan.xingdongweitu.com)** *(Flagship Production Deployment)* — An AI narrative and living-world creation platform built directly on `rena`'s Living Ontology engine and W3C graph foundation for structured world memory, epistemic consistency, and long-horizon causal continuity.
- **[SoundStone (响石)](https://soundstone.xingdongweitu.com)** — Companion creative AI product in the Xingdongweitu ecosystem.
- **Official OSS Container Image** — [`quay.io/xingdongweitu/rena`](https://quay.io/repository/xingdongweitu/rena).

Using `rena` in production, research, or an open-source project? Open a PR to add your project to **[docs/SHOWCASE.md](docs/SHOWCASE.md)**!

---

## Tutorials and Documentation

> *Note*: Detailed operational guides and the 20 task-oriented tutorials below are currently maintained in **Simplified Chinese (简体中文)** (full Chinese index in **[README.zh-CN.md](README.zh-CN.md)**). English translations and improvements are warmly welcomed via pull request!

| Area | Links |
| --- | --- |
| Overview & Reference | [User Guide Index](docs/user-guide/index.md) · [Quick Start](docs/user-guide/quickstart.md) · [Deployment](docs/user-guide/deployment.md) · [CLI](docs/user-guide/cli-reference.md) · [Config](docs/user-guide/configuration.md) · [Operations](docs/user-guide/operations.md) · [API & MCP](docs/user-guide/api-reference.md) · [Standards](docs/user-guide/standards.md) |
| Architecture & RFCs | [Architecture Overview](docs/architecture/README.md) · [Plugin Standard (`rena-plugin/1`)](docs/02-design/rena-plugin-standard.md) · [API Gateway Standard (`rena-api/1`)](docs/02-design/api/rena-api-standard.md) · [Community RFCs](docs/rfcs/README.md) · [Changelog](CHANGELOG.md) |
| Key Task Tutorials *(zh-CN)* | [Plugin Dev](docs/user-guide/howto/plugin-development.md) · [MCP Integration](docs/user-guide/howto/mcp-integration.md) · [SHACL Validation](docs/user-guide/howto/shacl-validation.md) · [Backup & PITR](docs/user-guide/howto/backup-pitr.md) · [Multi-Tenant Security](docs/user-guide/howto/security-multitenant.md) · [GraphRAG](docs/user-guide/howto/graphrag-pattern.md) · [Federated SERVICE](docs/user-guide/howto/federated-service.md) · [Kafka Streaming](docs/user-guide/howto/kafka-streaming.md) · [WebSocket Stream](docs/user-guide/howto/websocket-streaming.md) · [Embedded Wasm SDK](docs/user-guide/howto/embedded-sdk.md) |

---

## Contributing and License

- Organization-wide Code of Conduct, Issue/PR templates, and governance live in [`xdwt-ai/.github`](https://github.com/xdwt-ai/.github).
- Read **[CONTRIBUTING.md](CONTRIBUTING.md)** for the Open-Core contribution scope, DCO (`git commit -s`), and required checks, **[SECURITY.md](SECURITY.md)** for private vulnerability reporting, and **[docs/rfcs/README.md](docs/rfcs/README.md)** for public design proposals.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude rena-wasm --all-targets -- -D warnings
cargo test --workspace --exclude rena-wasm --no-fail-fast
python3 scripts/doc-smoke/links.py
```

Licensed under the **[Apache License, Version 2.0](LICENSE)**.
