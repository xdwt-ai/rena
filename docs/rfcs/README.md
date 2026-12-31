# Rena Community RFC Process

This directory hosts **public Request for Comments (RFC)** documents for **`xdwt-ai/rena`**.

The community RFC process is intentionally **decoupled from any internal or private engineering specifications**. Every accepted public API change, storage-format revision, query-semantics decision, or plugin contract evolution for the open-source distribution is proposed, reviewed, and archived openly in this directory under the Apache-2.0 license.

## When to Write an RFC

Open an RFC before implementing changes that affect:

- Public HTTP (`/v1/*`), Fuseki compatibility, or MCP (`/mcp`) wire contracts.
- Persistent storage formats (for example, `fmt v8` -> `v9`) or offline migration semantics.
- W3C RDF 1.2 / SPARQL 1.2 / SHACL 1.2 / OWL compatibility boundaries.
- Public plugin SPI (`rena-plugin/1`), Living Ontology vocabulary (`rmeta.ttl`), or CLI command/flag deprecation and removal.
- Security, isolation, or default-behavior changes impacting downstream users.

Bug fixes, documentation improvements, internal refactors, and additive optimizations with no public contract impact do not require an RFC — open a regular issue or pull request following [`xdwt-ai/.github`](https://github.com/xdwt-ai/.github).

## Lifecycle

1. **Draft** — Copy [`0000-template.md`](0000-template.md) to `0000-<short-kebab-title>.md` and open a Pull Request against `xdwt-ai/rena`. Do not assign a final RFC number yet.
2. **Discussion** — Reviewers and community members comment on motivation, alternatives, compatibility, security, and testability. The author updates the RFC in place.
3. **Final Comment Period (FCP)** — Once consensus forms, maintainers announce a 7-day FCP before moving the PR to merge or close.
4. **Accepted / Deferred / Withdrawn** — Upon acceptance, rename the file with the next sequential 4-digit number (for example, `0001-<title>.md`), set `Status: Accepted`, and link the tracking implementation issue(s).

## Design Principles

- **Domain neutrality**: Open-source core RFCs must remain general-purpose and must not hard-code single-customer or proprietary domain assumptions.
- **Standards first**: Prefer existing W3C, IETF (RFC), and OpenAPI conventions over bespoke protocols.
- **Backwards compatibility & honest deprecation**: Breaking changes require a clear deprecation window (e.g., `Deprecation` and `Sunset` HTTP headers) and migration path.
- **Reproducible evidence**: Performance or conformance claims must include reproducible benchmarks or standard test suite results.

## Index

| RFC | Title | Status | Area |
| --- | --- | --- | --- |
| `0000` | [RFC Template](0000-template.md) | Template | Process |

---

## Ecosystem

`rena` is maintained by [Xingdongweitu (星动位图)](https://www.xingdongweitu.com) and powers flagship production deployments including [TianQuan (天权)](https://tianquan.xingdongweitu.com) alongside ecosystem products such as [SoundStone (响石)](https://soundstone.xingdongweitu.com). See [Who Uses Rena](../SHOWCASE.md) for community and production listings.
