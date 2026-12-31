<div align="center">

<img src="docs/user-guide/assets/logo.svg" alt="rena" width="120">

# rena

**[English](README.md)** | **简体中文**

**AI 原生本体数据库引擎（AI-Native Ontology Database）—— 让知识可计算，让 AI 有据可依**

*Rust 原生 W3C 图谱引擎与开源活态本体（Living Ontology）· 单机无限核 · Apache-2.0*

[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Container](https://img.shields.io/badge/container-quay.io%2Fxingdongweitu%2Frena-3f7fba.svg)](https://quay.io/repository/xingdongweitu/rena)
[![Rust](https://img.shields.io/badge/rust-1.96-orange.svg)](https://www.rust-lang.org/)
[![SPARQL 1.1](https://img.shields.io/badge/W3C%20SPARQL%201.1-527%2F531%20raw%20(REC)-brightgreen.svg)](docs/user-guide/standards.md)
[![SPARQL 1.2](https://img.shields.io/badge/W3C%20SPARQL%201.2%20(实验性)-251%2F251%20raw-yellow.svg)](docs/user-guide/standards.md)
[![SHACL 1.2](https://img.shields.io/badge/W3C%20SHACL%201.2%20(实验性)-605%2F605%20raw-yellow.svg)](docs/user-guide/standards.md)
[![RDF 1.2](https://img.shields.io/badge/W3C%20RDF%201.2%20(实验性)-351%2F351%20raw-yellow.svg)](docs/user-guide/standards.md)

[成熟度说明](#成熟度说明稳定特性-vs-实验性特性) · [活态本体（类 Palantir）](#什么是活态本体-基于-w3c-标准的开源版类-palantir-本体论实现) · [核心特性](#核心特性) · [性能对比](#性能对比) · [功能对比](#功能对比) · [快速上手](#快速上手) · [中文教程](#每个功能怎么用中文任务教程) · [生态展示](#生态与生产展示)

</div>

---

**rena**（`xdwt-ai/rena`）是一款由 **[星动位图（Xingdongweitu）](https://www.xingdongweitu.com)** 开源并维护的 Rust 原生知识图谱数据库与活态本体底座。单个无 JVM 二进制 **`rena`** 集成 W3C RDF/SPARQL/SHACL/OWL 推理引擎、面向亿级数据优化的 `fmt v8` 冷热分层存储、向量化 SIMD 执行与 CBO 优化器、统一 HTTP GVR + OpenAPI 3.1 + Streamable HTTP MCP 网关、可插拔 Apache Jena / Fuseki 协议兼容层以及内嵌式 WebAssembly SDK（`rena-wasm`）。

本仓库采用 **Apache-2.0** 协议开源，**单机版不限 CPU 核数、不限内存、不限图谱规模**。

> **官方开源镜像仓库**：[`quay.io/xingdongweitu/rena`](https://quay.io/repository/xingdongweitu/rena)（仅发布 Apache-2.0 开源单机镜像）。  
> **仓库地址**：主仓 [GitHub (`xdwt-ai/rena`)](https://github.com/xdwt-ai/rena) · 镜像组织 [GitCode (`xdwt-ai`)](https://gitcode.com/xdwt-ai)。

<p align="center">
  <img src="docs/user-guide/assets/rena-product-infographic.png" alt="Rena — AI Native 本体数据库引擎架构图" width="96%">
  <br>
  <sub>注：上图为官网经典架构图。自 <code>v0.12.x</code> 起，底部“活态本体与系统动力学（<code>lo/v1</code> + 原生 <code>RK4/RK45</code> ODE 演化）”已作为<strong>实验性特性</strong>内置于引擎内核。</sub>
</p>

---

## 成熟度说明：稳定特性 vs 实验性特性

> **生产选型前请务必区分“稳定正式能力”与“实验室/实验性特性”。**

| 成熟度分级 | 涵盖能力 | 生产使用建议 |
| --- | --- | --- |
| **生产就绪（Stable）** | W3C 正式推荐标准（**RDF 1.1**、**SPARQL 1.1** Query/Update/Protocol/GSP/Service Description/联邦 `SERVICE`、**SHACL 1.0/1.1**、**OWL 2 EL/QL/RL**、**JSON-LD 1.1**、**RDF-Canon 1.0**）；`fmt v8` 冷热分层存储、CBO 优化器、1024 行 SIMD Morsel 与 WCOJ；MVCC + WAL 组提交 + 在线备份与 PITR；Argon2id Basic Auth / per-dataset ACL / TLS / 限流；HNSW 向量 kNN；Kafka `exactly-once` 摄入（`--features kafka`）；WebSocket 邻域流；统一 `/v1/*` + OpenAPI 3.1 + `/mcp` 网关；Fuseki 兼容层（可 `--compat-fuseki=false` 卸载）；`/ui` 控制台；`rena-wasm` SDK。 | 推荐用于单机生产环境。 |
| **实验性特性（Experimental · 慎用）** | **1. W3C 1.2 草案标准族** —— RDF 1.2（CRD/WD）、SPARQL 1.2（WD）、SHACL 1.2（WD）、SPARQL 1.2 RL（WD），当前对齐 W3C `2026-11-28` 草案基线。<br>**2. 活态本体（Living Ontology：`lo/v1` / ON-HDS）** —— 连续/离散混合动力学（RK4/RK45）、四值认知投影、`rmeta.ttl` v2、Mandatory Marking 行级安全、持久稀疏账本与非回溯纪元演进。 | **尚未最终定稿，生产环境请慎用。** W3C 1.2 全家族仍处于草案阶段（未晋升为正式 REC），活态本体 API 与元本体词表也在快速演进中，**后续版本可能发生不兼容的重大改动**。对长期兼容性要求高的生产系统请优先使用 W3C 1.1 接口。 |

---

## 什么是活态本体？—— 基于 W3C 标准的开源版类 Palantir 本体论实现

多数图数据库只存储静态三元组或属性边。**Living Ontology（活态本体，`lo/v1` / ON-HDS）实质上是基于 W3C 开放标准的开源版类 Palantir Operational Ontology 实现** —— 在单个 Apache-2.0 Rust 二进制内，把语义知识转化为可计算、受治理、可供 **AI Agent、GraphRAG 与业务决策系统** 直接调用的活态世界模型，**零私有协议与厂商锁定**。

| 业务本体论要素 | Palantir Foundry Ontology（闭源商业） | `rena` 活态本体（Apache-2.0 开源 · W3C 原生） |
| --- | --- | --- |
| **Objects / Links / 语义建模** | 专有对象与链接模型 | **W3C 开放标准**：`RDF 1.1` / `OWL 2`（*稳定*）+ `RDF 1.2` / `SPARQL 1.2`（*实验性*），可移植零锁定 |
| **Actions / 受控写入治理** | 审批式 Action 写回 | **SHACL 约束校验** + 原子事务 `/commit` + **草稿 → 提议 → 审批** 写入流 |
| **Functions / 假设推演仿真** | 专有计算与仿真管线 | **SPARQL + 规则推理 + 原生混合 `RK4/RK45` ODE 演化**（`/evolve`、`/explorer:simulate`）（*实验性*） |
| **Security / Marking 权限** | 细粒度企业级 Marking | **Mandatory Marking 行级安全（RLS）**、默认拒绝与零信息泄露 `404`（*实验性*） |
| **AI Agent 工具集成** | AIP 内部工具链 | **进程级 Streamable HTTP `/mcp` 网关**、14 个领域中性 `lo_*` 与 OAG 工具 + **HNSW 向量 kNN** |

> *成熟度提示*：W3C 1.1 存储/查询/SHACL/OWL 与 `/v1/*` + `/mcp` 网关已达**生产就绪（Stable）**；W3C 1.2 草案族与活态本体（`lo/v1`）为**实验性特性**，定稿前可能存在不兼容改动。

---

## 核心特性

- **单一零 JVM 二进制 `rena`**：集成 `serve` / `load` / `bulk-load` / `migrate` / `restore` / `init` / `help` 七个子命令（含离线有界内存 `bulk-load`、`v4/v5/v6/v7 → v8` 只读迁移），无外部运行时与 GC 停顿。
- **自研统一 API 与 MCP 网关（`rena-apiserver`）**：遵循 `rena-api/1` 提供 `/v1/health`、`/v1/plugins`、动态 OpenAPI 3.1.0（`/v1/openapi.json`）、`/v1/datasets` 生命周期控制面（CRUD + `compact` + `backup`）、快捷路径 `/v1/datasets/{dataset}/{group}/*` 及进程级 Streamable HTTP **`/mcp`**（`rmcp 3.12.0`，支持三档主体权限夹紧）。
- **轻量插件标准（`rena-plugin/1`）与可插拔兼容层**：统一注册 `Capability` / `Extension` / `Compat` 插件。Apache Jena / Fuseki 协议兼容层默认挂载为 `rena.compat.fuseki`，可通过 `--compat-fuseki=false` 一键卸载，或使用 `--disable-plugin <ID>` 停用指定插件。
- **亿级 `fmt v8` 分层存储与向量化引擎**：64-bit 保序内联 `TermId` 编码、延迟解码、2-bit 优先级 CLOCK 冷块缓存、MCV/直方图 CBO、1024 行 SIMD Morsel 与 WCOJ 多表连接、WAL 组提交、崩溃恢复与 `--memory-budget-mb` 统一预算（Linux/Unix 默认 `tikv-jemallocator`，Windows 默认 `mimalloc`）。
- **W3C 标准符合性**：
  - *稳定（REC）*：SPARQL 1.1 `527/531` raw（`99.2%`，adj `100.0%`）、SHACL 1.1 `120/120`、RDF 1.1 七套件门禁、OWL 2 EL/QL/RL（含删除级联与证明链）、JSON-LD 1.1、RDF-Canon 1.0。
  - *实验性（W3C 1.2 草案，`2026-11-28`）*：RDF 1.2 `351/351` + `rdf-semantics` `29/29`、SPARQL 1.2 `251/251`、SHACL 1.2 `605/605`（含 Inference Rules）、SPARQL 1.2 RL `367/367`。
- **活态本体内核（*实验性*）**：原生世界状态图、Belnap 四值认知非干涉投影、RK4/RK45 ODE + 离散混合动力学、Mandatory Marking RLS、持久稀疏账本、MUS 最小瓶颈割集诊断与非回溯 `SchemaEpoch N+1` 演进。
- **运维、安全与嵌入式**：在线备份与 PITR 时点恢复、Argon2id Basic Auth、per-dataset ACL、纯 Rust TLS（`rustls` + `ring`）、白名单 SSRF 防护、限流、HNSW 向量近似/精确 kNN、WebSocket 图邻域流、可选 Kafka `exactly-once` 摄入（`--features kafka`）、`/ui` Web 控制台及 ~2 MB 进程内嵌 **`rena-wasm`** SDK（Node.js + Web ESM）。

---

## 性能对比

> 以下跨引擎 **100M（亿级）三元组**实测基准运行于原生 **`aarch64`（16 vCPU、25.0 GiB cgroup v1、0 Swap、`mincore()=0.0%` 清页缓存、默认参数零隐藏调优）**，同框对标全部 **5 款三方引擎**：**QLever `v0.7.0`**（静态只读）、**Virtuoso `7.2.17`**、**Oxigraph `0.5.14`**、**Apache Jena Fuseki `6.4.0`（TDB2）** 与 **Neo4j CE `5.26.0`**（LPG/Cypher）。

| 1. 亿级批量装载吞吐 | 2. 亿级落盘索引体积 |
| --- | --- |
| ![100M 批量装载吞吐](docs/user-guide/assets/perf-100m-load-tps.svg) | ![100M 落盘索引体积](docs/user-guide/assets/perf-100m-disk.svg) |
| 3. 亿级峰值内存 RSS | 4. WatDiv 100M 核心复杂查询 |
| ![100M 峰值内存 RSS](docs/user-guide/assets/perf-100m-memory.svg) | ![WatDiv 100M 核心复杂查询](docs/user-guide/assets/perf-watdiv-100m-complex.svg) |
| 5. BSBM 100M 六引擎查询全貌 | 6. 亿级全量查询几何平均加速比 |
| ![BSBM 100M 六引擎查询全貌](docs/user-guide/assets/perf-bsbm-100m-queries.svg) | ![100M 全量查询几何平均加速比](docs/user-guide/assets/perf-100m-geomean-speedup.svg) |
| 7. Rena 代际演进跃迁 | 8. 1M 装载 / 并发 OLTP / 历史倍率 / Wasm |
| ![Rena 代际演进跃迁](docs/user-guide/assets/perf-rena-evolution.svg) | ![1M 装载、并发与 Wasm](docs/user-guide/assets/perf-1m-oltp-embedded.svg) |

| 维度 | `rena v0.12.0`（读写 + MVCC） | 同机三方对比要点 | 结论 |
| --- | --- | --- | --- |
| **WatDiv 100M 磁盘** | **`2,355.7 MiB`** | QLever `2,990.7` / Virtuoso `3,970.0` / Oxigraph `9,706.9` | **全场最小**（较静态只读 QLever 小 **21.2%**） |
| **BSBM 100M 装载** | **`152.7s`（`655k t/s`）** | QLever `181.5s` / Virtuoso `139.7s` / Oxigraph `311.4s` / Fuseki `2,991.4s` | **反超 QLever 1.19×**，Load RSS 低 **4.62×** |
| **WatDiv 100M 复杂查询** | **`F3 3.24 / C1 16.36 / C2 27.73 / C3 2,706 ms`** | QLever `9.88 / 24.24 / 71.79 / 10,014` · Virtuoso `10.38 / 53.41 / 72.37 / 10,883*` | **四题全胜**（几何平均 **3.10× vs QLever**、**2.73× vs Virtuoso**、**21.67× vs Oxigraph**） |
| **BSBM 100M 跨引擎查询** | **`BI1 2.25ms / E5 33.53ms / BI2 59.84ms`** | Neo4j `BI1 13,198ms` · Virtuoso `54.7ms` · Fuseki `E5/BI1 503` | **`12/12` 全胜 Neo4j（`12.31×`）**、`11/12` 胜 Oxigraph、`10/10` 胜 Fuseki、`8/12` 胜 QLever & Virtuoso |
| **1M 实时并发 OLTP** | **`7,682.4 ok_rps`（0 错误，`517.8 MiB`）** | 90/10 读写并发；`J1=35.8ms` · `SRL=4.47ms` | 并发吞吐与内存稳居第一梯队 |
| **诚实短板（待优化）** | BSBM 长文本盘占 `6.76 GiB` / `BI2 59.84ms` / `E5 33.53ms` | 静态只读 QLever：`3.60 GiB` / `1.40ms` / `4.38ms` | 已如实披露并列为后续优化靶点 |

*注：Neo4j 使用 Cypher，不参与 SPARQL 语法对比，仅列图负载能力维度。*

---

## 功能对比

> 对比口径：QLever `v0.7.0`（静态只读）、Virtuoso `7.2.17` 开源版、Apache Jena/Fuseki `6.4.0`、Neo4j CE `5.26`、Oxigraph `0.5.14` 与 **`rena v0.12.0`（Apache-2.0 开源单机版）**。✔ = 原生支持；◐ = 有限/需插件/企业版；✘ = 不支持。

| 能力 | `rena`（开源版） | QLever (只读) | Virtuoso | Jena/Fuseki | Neo4j | Oxigraph |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| SPARQL 1.1 查询/更新（REC，联邦 `SERVICE` / WCOJ） | ✔ | ◐ 只读 | ✔ | ✔ | ✘ | ✔ |
| RDF 1.1 / JSON-LD 1.1 / RDF-Canon 1.0（REC） | ✔ | ✔ | ◐ | ✔ | ✘ | ✔ |
| SHACL 1.1 校验（REC） | ✔ `120/120` | ✘ | ✘ | ✔ | ✘ | ✘ |
| OWL 2 EL / QL / RL 推理（删除级联/证明链） | ✔ | ✘ | ◐ | ✔ RL | ✘ | ✘ |
| SPARQL 1.2 草案（*实验性*） | ✔ `251/251` | ◐ | ✘ | ◐ | ✘ | ◐ |
| SHACL 1.2 草案含 Rules（*实验性*） | ✔ `605/605` | ✘ | ✘ | ✘ | ✘ | ✘ |
| RDF 1.2 草案语法与语义（*实验性*） | ✔ `351/351` | ◐ | ✘ | ◐ | ✘ | ◐ |
| 活态本体 / ON-HDS（*实验性*） | ✔ | ✘ | ✘ | ✘ | ✘ | ✘ |
| 统一 GVR 动态网关（`/v1/*` + OpenAPI 3.1） | ✔ | ✘ | ✘ | ✘ | ✘ | ✘ |
| 进程级 Streamable HTTP MCP 网关（`/mcp`） | ✔ | ✘ | ✘ | ✘ | ✘ | ✘ |
| 轻量插件标准与可插拔兼容层（`rena-plugin/1`） | ✔ | ✘ | ◐ | ◐ Java | ◐ JVM | ✘ |
| 在线备份 + 时点恢复（PITR） | ✔ | ✘ | ✔ | ◐ | ◐ 企业版 | ✘ |
| Kafka 流式摄入（`exactly-once`，可选 feature） | ✔ | ✘ | ✘ | ✘ | ◐ 生态 | ✘ |
| 向量 kNN（HNSW 近似 + 精确） | ✔ | ✘ | ✘ | ✘ | ✔ | ✘ |
| 多租户 Auth（Argon2id）/ ACL / TLS / 限流 | ✔ | ✘ | ◐ | ◐ | ◐ 企业版 | ✘ |
| 嵌入式形态（进程内免服务） | ✔ Wasm ~2MB | ✘ | ✘ | ✔ JVM | ✘ | ✔ |
| 单二进制部署（无 JVM / GC） | ✔ | ✔ | ✘ | ✘ | ✘ | ✔ |
| Web 管理控制台 | ✔ `/ui` | ◐ | ✔ | ◐ | ✔ | ✘ |
| **多节点分布式高可用集群（Multi-Raft）** | **◐ 企业版** | ✘ | ◐ 商业版 | ✘ | ◐ 企业版 | ✘ |

*Open-Core 边界*：本开源仓库提供**无核数、无内存、无规模限制**的完整 Apache-2.0 **单机版**引擎；多节点共识复制、分片集群、跨地域联邦、在线均衡扩容及商业授权能力由独立商业发行版提供。

---

## 快速上手

### 方式一：下载多平台预编译产物与 Wasm SDK

前往 [**GitHub Releases**](https://github.com/xdwt-ai/rena/releases) 下载对应平台归档与 `SHA256SUMS.txt`：
- Linux：`x86_64-unknown-linux-gnu` · `aarch64-unknown-linux-gnu`
- macOS：`aarch64-apple-darwin`（Apple Silicon）· `x86_64-apple-darwin`（Intel）
- Windows：`x86_64-pc-windows-msvc`
- WebAssembly SDK：`rena-wasm-<tag>-wasm32-unknown-unknown.tar.gz`（含 Node.js 与 Web ESM 胶水）

```bash
tar -xzf rena-v0.12.1-x86_64-unknown-linux-gnu.tar.gz
./rena serve --storage disk --dir ./rena-data --port 3080
```

### 方式二：Docker 运行官方开源镜像

```bash
docker run -d --name rena \
  -p 3080:3045 \
  -v rena-data:/data \
  quay.io/xingdongweitu/rena:0.12.1
```

### 方式三：从源码编译

```bash
git clone https://github.com/xdwt-ai/rena.git && cd rena
cargo build --release -p rena
./target/release/rena serve --storage disk --dir ./rena-data --port 3080
# 仅开放 /v1/* 与 /mcp（关闭 Fuseki 兼容层）：
# ./target/release/rena serve --storage disk --dir ./rena-data --port 3080 --compat-fuseki=false
```

### 验证接口

```bash
curl -s http://127.0.0.1:3080/v1/health
curl -s http://127.0.0.1:3080/v1/plugins
curl -s http://127.0.0.1:3080/v1/openapi.json

# 创建 Dataset 并通过 Fuseki 兼容端点写入与查询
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

浏览器访问 **http://127.0.0.1:3080/ui** 即可使用内置管理控制台、查询编辑器、图探索、SHACL 校验及活态本体工作台。

---

## 每个功能怎么用（中文任务教程）

> 完整文档索引见 [用户文档总览](docs/user-guide/index.md)；以下为全部公开的 **20 篇场景向实操教程 + 专题与参考文档**：

| 想做什么 | 教程 / 指南 |
| --- | --- |
| 10 分钟跑通统一网关、MCP 与 SPARQL | [Quick Start](docs/user-guide/quickstart.md) |
| 体验活态本体 / ON-HDS 引擎（*实验性*） | [ON-HDS 世界因果引擎指南](docs/user-guide/world-causal-engine.md) |
| 开发自定义 `rena-plugin/1` 插件（HTTP + MCP 同源） | [插件开发与接入](docs/user-guide/howto/plugin-development.md) |
| 接入统一 Streamable HTTP `/mcp` 与主体权限裁剪 | [MCP 接入](docs/user-guide/howto/mcp-integration.md) |
| 给 Agent 配记忆与会话（draft → promote 审批） | [Agent 记忆与会话](docs/user-guide/howto/agent-memory.md) |
| 注册 OAG 工具与 Action 副作用 / 撤销 / 批量 | [OAG 工具与动作](docs/user-guide/howto/oag-tools-action.md) · [webhook / revert / batch](docs/user-guide/howto/action-webhook-revert.md) |
| 事件效应建模与 `holdsAt` 时态查询 | [Event Calculus](docs/user-guide/howto/event-calculus.md) |
| 命名图 CoW 分叉与假设推演 | [scenario 假设分析](docs/user-guide/howto/scenario-whatif.md) |
| 拼装 GraphRAG 检索链路（`ppr` + kNN + 自演化） | [GraphRAG 检索模式](docs/user-guide/howto/graphrag-pattern.md) |
| 接入外部模型做候选打分与排序 | [neurosym 打分](docs/user-guide/howto/neurosym-scoring.md) |
| SHACL 1.1/1.2 数据质量校验与推理规则 | [SHACL 校验与规则](docs/user-guide/howto/shacl-validation.md) |
| 跨实例联邦查询（`SERVICE` + SSRF 白名单） | [联邦查询](docs/user-guide/howto/federated-service.md) |
| 实时订阅图邻域更新（WebSocket 二进制帧流） | [WebSocket streaming](docs/user-guide/howto/websocket-streaming.md) |
| Kafka 流式摄入（`exactly-once` 游标与死信） | [Kafka 流式摄入](docs/user-guide/howto/kafka-streaming.md) |
| 在线备份与时点恢复（PITR） | [备份与 PITR](docs/user-guide/howto/backup-pitr.md) |
| 零停机在线本体升级与版本钉扎 | [在线本体迁移](docs/user-guide/howto/ontology-migration.md) |
| 物理 dataset 导出与 `v4/v5/v6/v7 → v8` 迁移 | [物理传输与迁移](docs/user-guide/howto/physical-dataset-transport.md) · [v5 迁移说明](docs/user-guide/howto/migrate-v5.md) |
| 多租户安全装配（Argon2id / ACL / TLS / 限流） | [多租户安全](docs/user-guide/howto/security-multitenant.md) |
| ON-HDS 动力学与 `tools/rena-sd` 离线 XMILE 1.0 桥接 | [动力学与 XMILE 桥接](docs/user-guide/howto/system-dynamics.md) |
| 浏览器 / Node 进程内嵌引擎（`rena-wasm` SDK） | [嵌入式 SDK](docs/user-guide/howto/embedded-sdk.md) |

**参考手册与标准文档**：[部署指南](docs/user-guide/deployment.md) · [CLI 参考](docs/user-guide/cli-reference.md) · [配置参考](docs/user-guide/configuration.md) · [运维手册](docs/user-guide/operations.md) · [HTTP API 与 MCP 参考](docs/user-guide/api-reference.md) · [标准符合性](docs/user-guide/standards.md) · [架构总览](docs/architecture/README.md) · [插件标准 (`rena-plugin/1`)](docs/02-design/rena-plugin-standard.md) · [网关标准 (`rena-api/1`)](docs/02-design/api/rena-api-standard.md) · [变更日志](CHANGELOG.md)

---

## 从 Jena/Fuseki 迁移

- **默认开箱兼容**：`rena serve` 默认挂载 `Compat` 插件 `rena.compat.fuseki`，现有 SPARQL Query / Update / GSP 客户端只需将 Base URL 指向 `rena` 即可平滑切换；如需纯 `/v1/*` + `/mcp` 模式可追加 `--compat-fuseki=false`。
- **存储版本升级**：当前存储格式为 `fmt v8`，从 `v4`/`v5`/`v6`/`v7` 升级需停写后执行只读离线迁移：`rena migrate --from <旧目录> --to <新目录>`。详见 [部署指南](docs/user-guide/deployment.md)。

---

## 生态与生产展示

`rena` 由 **[星动位图（Xingdongweitu）](https://www.xingdongweitu.com)** 开源并持续维护，已在以下生产与生态产品中落地应用：

- **[TianQuan（天权）](https://tianquan.xingdongweitu.com)**（旗舰生产产品）—— 基于 `rena` 的 Living Ontology 活态本体与 W3C 图谱底座构建的 AI 叙事与活态世界创作平台，提供结构化世界记忆、认知一致性与长周期因果连续性支撑。
- **[SoundStone（响石）](https://soundstone.xingdongweitu.com)** —— 星动位图创意 AI 生态产品。
- **官方开源镜像** —— [`quay.io/xingdongweitu/rena`](https://quay.io/repository/xingdongweitu/rena)。

如果您在生产、科研或开源项目中使用了 `rena`，欢迎提交 PR 将项目登记到 **[docs/SHOWCASE.md](docs/SHOWCASE.md)**！

---

## 参与贡献与开源协议

- 组织级行为准则、Issue/PR 模板与治理规范见 [`xdwt-ai/.github`](https://github.com/xdwt-ai/.github)。
- 公共接口、存储格式、语义边界与插件契约的重大变更请通过 **[社区 RFC 流程](docs/rfcs/README.md)** 评审。
- 贡献范围与 DCO（`git commit -s`）说明见 **[CONTRIBUTING.md](CONTRIBUTING.md)**；安全漏洞请勿公开提 Issue，请按 **[SECURITY.md](SECURITY.md)** 私密上报。

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude rena-wasm --all-targets -- -D warnings
cargo test --workspace --exclude rena-wasm --no-fail-fast
python3 scripts/doc-smoke/links.py
```

本项目基于 **[Apache License, Version 2.0](LICENSE)** 协议开源。
