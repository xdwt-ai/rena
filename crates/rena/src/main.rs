//! rena — 统一服务端二进制入口（P0：serve/load 冒烟链路；批 H T1：--storage disk 装配；
//! 批 H T3：--load-root LOAD 白名单配置入口，ADR-H3④）
//!
//! 薄壳（功能详细设计 §3.8）：只做参数解析/装配/输出格式化，全部逻辑委托
//! rena-rdf（Turtle 解析）/ rena-storage（MemoryDataset/DiskDataset）/ rena-fuseki（build_router_with_config）。
//! 批 H T1（ADR-H1）：serve 增 --storage memory|disk + --dir（disk 时必填），
//! 两分支分别单态化 build_router_with_config::<MemoryDataset>/::<DiskDataset>（单进程单引擎类型）。

use clap::{Parser, Subcommand, ValueEnum};
use rena_rdf::parser::{ntriples::NTriplesParser, turtle::TurtleParser, RdfParser};
use rena_rdf::Quad;
use rena_storage::{Dataset, DiskDataset, MemoryDataset, WriteTx};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
mod apiserver_wiring;
mod bulk_load_cli;
mod migrate_cli;
mod oag_mcp_plugin;
mod ui_options;

/// Issue #149（`RENA-DATASET-08`）：原生服务端二进制默认全局内存分配器。
/// - Unix（Linux 生产容器 / macOS）：`tikv-jemallocator` + 后台低延迟页归还配置；
/// - Windows（GNU / MSVC 双工具链）：`mimalloc`；
///
/// 使用 `--no-default-features` 编译可无改动回退系统分配器做同版本 A/B 对照。
#[cfg(all(feature = "perf-alloc", unix))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Linux jemalloc 默认运行参数（严格对齐 C ABI `const char *_rjem_malloc_conf`）：
/// 启用后台回收线程并将 dirty/muzzy decay 压至 1s，兼顾高并发低锁吞吐与压测后迅速归还空闲物理页
/// （无需外部环境变量调参；运维仍可通过 `_RJEM_MALLOC_CONF` 覆盖）。
#[cfg(all(feature = "perf-alloc", target_os = "linux"))]
#[repr(transparent)]
struct JemallocConfPtr(*const std::ffi::c_char);
#[cfg(all(feature = "perf-alloc", target_os = "linux"))]
unsafe impl Sync for JemallocConfPtr {}

#[cfg(all(feature = "perf-alloc", target_os = "linux"))]
#[export_name = "_rjem_malloc_conf"]
#[used]
static JEMALLOC_CONF: JemallocConfPtr =
    JemallocConfPtr(c"background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:1000".as_ptr());

#[cfg(all(feature = "perf-alloc", windows))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(all(feature = "perf-alloc", unix))]
const ACTIVE_ALLOCATOR: &str = "jemalloc";

#[cfg(all(feature = "perf-alloc", windows))]
const ACTIVE_ALLOCATOR: &str = "mimalloc";

#[cfg(not(all(feature = "perf-alloc", any(unix, windows))))]
const ACTIVE_ALLOCATOR: &str = "system";

/// `--storage-ifa` / `--storage-cold-tier` 开关取值
#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliOnOff {
    On,
    Off,
}

/// `--cold-read-mode` 取值（Issue #154：`auto` 在 Unix 选 `mmap`、Windows 选 `paged`、`wasm32` 选 `in-memory`）
#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliColdReadMode {
    Auto,
    Mmap,
    Paged,
    InMemory,
}

impl From<CliColdReadMode> for rena_storage::ColdReadMode {
    fn from(m: CliColdReadMode) -> Self {
        match m {
            CliColdReadMode::Auto => Self::Auto,
            CliColdReadMode::Mmap => Self::Mmap,
            CliColdReadMode::Paged => Self::Paged,
            CliColdReadMode::InMemory => Self::InMemory,
        }
    }
}

/// `--storage-verify-on-open` 取值（Issue #194：`fast` 快速清单/头尾校验 / `full` 全量块级巡检）
#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliVerifyOnOpenMode {
    Fast,
    Full,
}

impl From<CliVerifyOnOpenMode> for rena_storage::VerifyOnOpenMode {
    fn from(m: CliVerifyOnOpenMode) -> Self {
        match m {
            CliVerifyOnOpenMode::Fast => Self::Fast,
            CliVerifyOnOpenMode::Full => Self::Full,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct MemoryGovernanceOptions {
    storage_ifa: bool,
    storage_cold_tier: bool,
    cold_read_mode: rena_storage::ColdReadMode,
    verify_on_open: rena_storage::VerifyOnOpenMode,
    plan: rena_storage::MemoryBudgetPlan,
}

impl MemoryGovernanceOptions {
    fn disk_options(self) -> rena_storage::DiskOptions {
        rena_storage::DiskOptions {
            enable_ifa: self.storage_ifa,
            cold_tier_enabled: self.storage_cold_tier,
            cold_read_mode: self.cold_read_mode,
            verify_on_open: self.verify_on_open,
            ..rena_storage::DiskOptions::default().with_memory_budget(&self.plan)
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct CliMemoryInputs {
    memory_budget_mb: Option<usize>,
    dict_cache_max_mb: Option<usize>,
    page_cache_max_mb: Option<usize>,
    storage_ifa: Option<CliOnOff>,
    storage_cold_tier: Option<CliOnOff>,
    cold_read_mode: Option<CliColdReadMode>,
    verify_on_open: Option<CliVerifyOnOpenMode>,
    cold_freeze_threshold: Option<usize>,
    cold_cache_max_mb: Option<usize>,
    dict_forward_cache_max_mb: Option<usize>,
    dict_str_index_cache_max_mb: Option<usize>,
    dict_freeze_threshold: Option<usize>,
    ifa_cache_max_mb: Option<usize>,
    rdf12_cache_max_mb: Option<usize>,
    rdf12_freeze_threshold: Option<usize>,
    wal_checkpoint_mb: Option<usize>,
    aux_cache_max_mb: Option<usize>,
    global_query_memory_mb: Option<usize>,
}

/// --reasoning 值（批 AV：clap ValueEnum → fuseki ReasonerConfig）
#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliReasoner {
    OwlRl,
    Rdfs,
    /// 批 CE（P2 #9）：OWL EL profile（consequence-based 分类语义，
    /// EL 补全规则表 + Skolem 哨兵）
    OwlEl,
    /// 批 CE（P2 #9）：OWL QL profile（PerfectRef 查询重写——
    /// 不重物化 ABox，重写后原生数据求值）
    OwlQl,
}

#[derive(Parser)]
#[command(name = "rena", version, about = "rena — AI Native KG 数据平台")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

/// 存储引擎（批 H T1·M-1：ValueEnum 解析期收敛取值，非法值由 clap 直接拒绝）
#[derive(Clone, Copy, Debug, ValueEnum)]
enum Storage {
    /// 内存引擎（默认）
    Memory,
    /// 落盘引擎（需配 --dir）
    Disk,
}

#[derive(Subcommand)]
// 批 AI（ADR-AI1~AI3）：Serve 变体随装配参数增长（auth-file/acl-file/tls
// 四件 String）越过 large_enum_variant 阈值——CLI 解析期一次性构造非热路径，
// 装箱重构不抵收益（注记豁免）
#[allow(clippy::large_enum_variant)]
enum Cmd {
    /// 启动 HTTP 服务（可选启动时加载 Turtle 文件）
    Serve {
        /// 启动时加载的 Turtle 文件
        #[arg(long)]
        load: Option<String>,
        /// 监听端口
        #[arg(long, default_value_t = 3030)]
        port: u16,
        /// 存储引擎：memory（默认，内存）| disk（落盘，需配 --dir）
        #[arg(long, value_enum, default_value_t = Storage::Memory)]
        storage: Storage,
        /// 落盘数据目录（--storage disk 时必填；解析期拦截，M-1）
        #[arg(long, required_if_eq("storage", "disk"))]
        dir: Option<String>,
        /// /update 端点 LOAD 本地路径白名单根（批 H T3，ADR-H3④；可重复；
        /// 另支持 env RENA_LOAD_ROOTS 以 `;` 分隔合并。空白名单 = 一切本地
        /// LOAD 拒绝，安全默认；配置即恢复 Fuseki 式本地 LOAD 能力）
        #[arg(long = "load-root")]
        load_root: Vec<String>,
        /// 单 dataset 注册名（批 Z ADR-Z1，默认 default）——真实客户端按
        /// Fuseki 根级约定 {base}/{ds}/sparql 路由（如 app-{project_id}），
        /// rena 的 /dataset/{ds}/... 经 baseURL 含路径段口径对接（接口文档
        /// E2E-011/G-6）；本参数把 serve 的单 dataset 注册键对齐客户端期望名。
        #[arg(long, default_value = "default")]
        dataset_name: String,
        /// unionDefaultGraph 数据集开关（批 I T2，ADR-I1；可重复，值为数据集名，
        /// serve 场景恒 default）：开启后该数据集无 GRAPH 的 BGP 在
        /// 「默认图 ∪ 全部命名图」上匹配（同 (s,p,o) 去重），对齐 Jena TDB2
        /// tdb2:unionDefaultGraph 语义；GRAPH 子句与写语义不变。
        /// 默认关（标准 SPARQL 语义）；本 flag 仅透传，SSOT 在 AppState 开关集
        #[arg(long = "union-default-graph")]
        union_default_graph: Vec<String>,
        /// 动态建库的 unionDefaultGraph 缺省（批 AA ADR-AA2）：经 /$/datasets
        /// admin API 创建的 dataset 默认开 unionDefaultGraph——典型裸
        /// WHERE 查询依赖 union 的部署形态（--union-default-graph 为静态名单，
        /// 动态库创建时尚不存在）
        #[arg(long = "union-default-graph-dynamic", default_value_t = false)]
        union_default_graph_dynamic: bool,
        /// Basic 认证凭证 user:pass（批 AB ADR-AB3，可重复 = 多用户）——
        /// 启用后除探活端点（/$/health、/$/ping、/dataset/$/ping）外全保护；
        /// 缺省不传 = 认证禁用（既有部署零破坏）。策略实现 = rena-server
        /// BasicAuthUsers（常量时间比较）。
        /// **开发态明文面**：生产态建议 `--auth-file` argon2id 哈希面
        /// （批 AI ADR-AI1）
        #[arg(long = "auth", value_name = "USER:PASS")]
        auth: Vec<String>,
        /// argon2id 哈希凭证文件（批 AI ADR-AI1；每行 `user:$argon2id$...`
        /// PHC 串，# 注释/空行跳过）——与 --auth 可并用（同键以文件为准）；
        /// 哈希参数取 PHC 串自带（推荐 argon2id 缺省 m=19456,t=2,p=1）。
        /// 批 AL（ADR-AL2）：行格式扩可选三段 `tenant:user:hash`（缺省段 =
        /// default 租户；租户名白名单 [A-Za-z0-9_-]；PHC 串无冒号 →
        /// 段数定歧义：两段 = 用户:哈希、三段 = 租户:用户:哈希）；
        /// WP-P2-3a 扩可选四段 `user:hash:principal:max_profile` 与五段 `tenant:user:hash:principal:max_profile`
        #[arg(long = "auth-file", value_name = "PATH")]
        auth_file: Option<String>,
        /// 为已配置的 `--auth` / `--auth-file` 账号绑定主体分类与 `/mcp` 最高档案：
        /// `[tenant:]user=principal[:max_profile]`（可重复，默认 fail-closed = `autonomous_agent:agent`）
        #[arg(long = "auth-principal", value_name = "SPEC")]
        auth_principal: Vec<String>,
        /// 为已配置的 `--auth` / `--auth-file` 账号绑定 Mandatory RLS marking 集合：
        /// `[tenant:]user=allow=M1,M2;deny=D1`（可重复，默认皆空 Fail-Closed）
        #[arg(long = "auth-markings", value_name = "SPEC")]
        auth_markings: Vec<String>,
        /// per-dataset ACL 规则文件（批 AI ADR-AI2；每行
        /// `[tenant:]user=datasets,r|rw|rwa`，`*` 双侧通配，# 注释/空行跳过；
        /// 未匹配 = 拒 fail-closed）。批 AL（ADR-AL2）：可选租户前缀段
        /// （缺省段 = default 租户；`*` 租户段 = 任意租户）。须与
        /// --auth/--auth-file 同时启用（ACL 以认证身份为键；缺认证 = 启动期
        /// 报错，M-2 fail-fast）
        #[arg(long = "acl-file", value_name = "PATH")]
        acl_file: Option<String>,
        /// 速率限制：每 key 每分钟 N 次（批 AL ADR-AL1；缺省不传 = 禁用，
        /// 既有部署零破坏）。key = 认证用户（租户:用户）优先，未认证请求
        /// 取客户端 IP（401 前爆破面同样被限）；超限 429 + Retry-After；
        /// 探活端点（/$/health、/$/ping、/dataset/$/ping）豁免
        #[arg(long = "rate-limit", value_name = "N")]
        rate_limit: Option<usize>,
        /// 速率限制突发粒度：任意 1 秒内至多 B 次（批 AL ADR-AL1；缺省 =
        /// --rate-limit N 即不单独收紧突发——单窗退化形态；须与
        /// --rate-limit 同启）
        #[arg(long = "rate-limit-burst", value_name = "B", requires = "rate_limit")]
        rate_limit_burst: Option<usize>,
        /// TLS 证书 PEM（批 AI ADR-AI3；与 --tls-key 成对给出后 HTTPS 监听
        /// ——rustls ring provider，无 C 构建链；TLS 终止于反代的部署形态
        /// 则本组参数不传即可）
        #[arg(long = "tls-cert", value_name = "PEM", requires = "tls_key")]
        tls_cert: Option<String>,
        /// TLS 私钥 PEM（批 AI ADR-AI3；与 --tls-cert 成对）
        #[arg(long = "tls-key", value_name = "PEM", requires = "tls_cert")]
        tls_key: Option<String>,
        /// dataset 数量配额上限（批 AC ADR-AC1；缺省 = 无上限）——含静态注册库
        /// 计数，动态建库（POST /$/datasets）超限 429
        #[arg(long)]
        max_datasets: Option<usize>,
        /// ActionType 定义文件（批 AO ADR-AO1；Turtle——含
        /// `?at a rena:ActionType` 定义 quads，谓词表照深查 01 §4.1）。
        /// 挂载后启用 action 端点（POST /dataset/{ds}/action/{本地名} 提交 /
        /// GET /dataset/{ds}/action 列表）；缺省不传 = action 面禁用（404，
        /// 既有部署零破坏）。装载 fail-fast：解析/编译任一失败即启动报错退出
        ///（不静默降级）；bulk-insert 端点独立于此参数恒可用（ADR-AO3）
        #[arg(long = "actions-file", value_name = "PATH")]
        actions_file: Option<String>,
        /// OAG tools 定义文件（批 AP ADR-AP2；Turtle——含
        /// `?t a oag:DataTool|oag:LogicTool|oag:ActionTool` 定义 quads，谓词
        /// 族照深查 03 §4.6：oag:name/description/sparql/param/functionIri/
        /// actionTypeIri/auditLevel）。挂载后启用 tools 端点（GET
        /// /dataset/{ds}/oag/tools 发现 + POST /dataset/{ds}/oag/tools/{name}
        /// 调用）；缺省不传 = tools 面禁用（404，既有部署零破坏）。装载
        /// fail-fast：解析/编译任一失败即启动报错退出（不静默降级）。
        /// Logic/Action 工具的进程内注册经 --actions-file 同源装配
        #[arg(long = "oag-tools-file", value_name = "PATH")]
        oag_tools_file: Option<String>,
        /// HTTP embedding provider 装配（批 AR ADR-AR3；可重复；形态
        /// `NAME=ENDPOINT[,DIM=N][,MAXBATCH=B][,TIMEOUTMS=T]`——endpoint 为
        /// 服务基地址，provider 拼接 /v1/embeddings〔OpenAI 兼容〕）。
        /// **DIM 必填**（dim 部署期配置铁律——禁止运行时探测，缺省解析期
        /// fail-fast）；MAXBATCH 缺省 32；TIMEOUTMS 缺省 30000（0 = 无限）。
        /// API key 走 secret 双通道：env `RENA_PROVIDER_KEY_{NAME}`（name
        /// 大写化下划线）——key 不进参数/日志（不变量 7）
        #[arg(long = "embedding-provider", value_name = "SPEC")]
        embedding_provider: Vec<String>,
        /// HTTP scorer provider 装配（批 AR ADR-AR3；同 SPEC 形态——DIM
        /// 不适用缺省忽略；endpoint 为服务基地址，provider 拼接 /score
        /// 〔自定最小 JSON 协议〕）。挂载后 rena:score 查询经真实 scorer
        /// 打分 + GET /$/neurosym/models 只读发现可用
        #[arg(long = "scorer-provider", value_name = "SPEC")]
        scorer_provider: Vec<String>,
        /// 推理装配（批 AV ADR-AV3）：owl-rl（78 条）/ rdfs（15 条）——update
        /// 写路径经临时 session 物化（Eager 同事务）+ GET /dataset/{ds}/explain
        /// 推理证明链端点可用；缺省不启用（零行为变化）
        #[arg(long = "reasoning", value_enum)]
        reasoning: Option<CliReasoner>,
        /// 打分缓存（批 AU 装配归口）：scorer 经 CachedScorer 装饰器 wrap——
        /// (候选全输入哈希, "name@version") 键 TTL 惰性剔除 + 容量驱逐
        #[arg(long = "score-cache", default_value_t = false)]
        score_cache: bool,
        /// 缓存 TTL 秒（--score-cache 时生效；默认 3600 = 深查 §8.3 小时级）
        #[arg(long = "score-cache-ttl-secs", default_value_t = 3600)]
        score_cache_ttl_secs: u64,
        /// 缓存容量上限（--score-cache 时生效；默认 100_000）
        #[arg(long = "score-cache-entries", default_value_t = 100_000)]
        score_cache_entries: usize,
        /// 慢查询日志阈值毫秒（批 BI 日志规范 R4，RENA-ARCH-002）：查询耗时
        /// 超阈值落 WARN 一行（含截断查询文本/ds/耗时/traceId 上下文——
        /// 对齐 PostgreSQL log_min_duration_statement 思路）；默认 5000，
        /// 0 = 关闭
        #[arg(long = "slow-query-ms", default_value_t = 5000)]
        slow_query_ms: u64,
        /// 批 BJ（工单 R3）：查询墙钟上限毫秒——超限服务端终止返回 400
        /// （含 count-all 纯扫型；0 = 引擎缺省 60s）
        #[arg(long = "max-query-ms", default_value_t = 0)]
        max_query_ms: u64,
        /// 批 BJ（工单 R3）：单查询物化行配额——超限终止（内存上界的行数
        /// 代理量纲；0 = 库缺省 2000 万行）
        #[arg(long = "max-query-records", default_value_t = 0)]
        max_query_records: u64,
        /// 批 BP（复评发现 3）：查询内存配额 MB（0=关；估算口径——
        /// 行数×均行宽 200B 换算，与 --max-query-records 取 min）
        #[arg(long = "max-query-memory-mb", default_value_t = 0)]
        max_query_memory_mb: u64,
        /// 批 BJ（工单 R5/R6）：GSP/bulk-insert 请求体上限 MB（0 = 缺省
        /// 2MB——axum DefaultBodyLimit 缺省口径；大批量装载可抬高）
        #[arg(long = "gsp-max-body-mb", default_value_t = 0)]
        gsp_max_body_mb: u64,
        /// 集群模式：初始成员表（批 BU ADR-BU5——逗号分隔节点号，如 "1,2,3"；
        /// 启用后本进程全部 dataset 以单 dataset 一个 Raft 组复制，写须发往
        /// leader，/$/cluster/status 可观测；阶段 1 = 高可用复制无分片）
        #[arg(
            long = "cluster-init",
            value_name = "IDS",
            requires = "cluster_node_id"
        )]
        #[cfg_attr(not(feature = "legacy-raft"), arg(hide = true))]
        cluster_init: Option<String>,
        /// 本节点号（须在 --cluster-init 成员表内）
        #[arg(long = "cluster-node-id", value_name = "N")]
        #[cfg_attr(not(feature = "legacy-raft"), arg(hide = true))]
        cluster_node_id: Option<u64>,
        /// 对端地址（可重复；形态 N=http://host:port；自身 id 条目忽略）
        #[arg(long = "cluster-peer", value_name = "N=ADDR")]
        #[cfg_attr(not(feature = "legacy-raft"), arg(hide = true))]
        cluster_peer: Vec<String>,
        /// 集群内部共享密钥（消息端点 X-Cluster-Secret 校验；集群网段仍建议隔离）
        #[arg(long = "cluster-secret", value_name = "S", requires = "cluster_init")]
        #[cfg_attr(not(feature = "legacy-raft"), arg(hide = true))]
        cluster_secret: Option<String>,
        /// 备份落盘目录（批 BV ADR-BV5；启用后 POST /$/datasets/{ds}/backup
        /// ?to=<文件名> 可用——文件名白名单内落此目录；缺省不传 = 备份端点
        /// 503 明确，不做静默降级）
        #[arg(long = "backup-dir", value_name = "PATH")]
        backup_dir: Option<String>,
        /// Agent 图粒度权限文件（批 BW ADR-BW4；每行 `agentId=scope1,scope2`
        /// ——scope ∈ readMemory|writeDraft|writeSession|submitPromote，
        /// # 注释/空行跳过；显式授予即全量替代基线〔fail-closed〕，未列
        /// agentId 走基线集）。缺省不传 = 基线集（全部 Agent 可写
        /// draft/session + 提交 promote，不可直写 semantic）。装载 fail-fast：
        /// 任一行非法（未知 scope/含 directWriteSemantic）即启动报错退出
        #[arg(long = "agent-permissions", value_name = "PATH")]
        agent_permissions: Option<String>,
        /// MCP Host 校验白名单（批 BX2 ADR-BX2-6-6；可重复 + 逗号分隔，
        /// 如 `rena:3030,example.com`——不带端口的条目匹配任意端口）。
        /// 缺省不传 = SDK loopback-only 缺省（localhost/127.0.0.1/::1）；
        /// **生产非 loopback 部署（docker/k8s 服务名访问）必须显式配置**，
        /// 否则 rmcp DNS rebinding Host 校验拒（403）；传入即整表替换
        /// 缺省集（loopback 仍需访问请显式列入）
        #[arg(
            long = "mcp-allowed-hosts",
            value_name = "HOSTS",
            value_delimiter = ','
        )]
        mcp_allowed_hosts: Vec<String>,
        /// Kafka 流式摄入（批 BY ADR-BY4；可重复，spec 形态
        /// `<name>=<brokers>/<topic>[?from=&format=&batch=&partition=]`——
        /// brokers 逗号分隔；from ∈ earliest|latest 缺省 earliest；
        /// format ∈ ntriples|nt|turtle 缺省 ntriples；batch 缺省 500；
        /// partition 缺省 0）。每流名一个摄入任务：游标进控制图
        /// `urn:rena:sys:stream:{name}`（重启续传）、非法行入死信图
        /// `urn:rena:sys:stream:{name}:deadletter`。v1 边界：绑定主 dataset
        ///（ADR-BY9——serve 单库形态，动态建库/多库态启动 fail-fast）；
        /// 需要 kafka feature 构建（cargo build --features kafka），否则
        /// 启动 fail-fast「本构建未启用 kafka feature」
        #[arg(long = "stream-kafka", value_name = "SPEC")]
        stream_kafka: Vec<String>,
        /// 向量字段声明（批 CE Wave 2b，P3 #14 复合向量键）：
        /// `IRI:DIM`（可重复；IRI = 承载谓语——rena:embedding 为内建缺省
        /// 字段无需声明）。未声明字段的 knn/knn_ann 查询不享受共享索引
        /// 缓存（fail-closed 回退查询期内建）+ 维度不符 WARN 可观测
        #[arg(long = "vector-field", value_name = "IRI:DIM")]
        vector_field: Vec<String>,
        /// SERVICE 联邦端点白名单（批 CE，P3 #4；可重复，host 粒度）。
        /// 缺省 = 仅 loopback（127.0.0.1/localhost/::1）；docker/k8s 跨实例
        /// 联邦须显式声明对端 host（SSRF 守卫 fail-closed）
        #[arg(long = "service-allowed-host", value_name = "HOST")]
        service_allowed_host: Vec<String>,
        /// Action webhook 出站白名单（批 CE，P3 #11；可重复，host 粒度）。
        /// 配置即启用投递（HttpSideEffectSink）；未配置 = 声明了 webhook 的
        /// ActionType 投递记审计 no_sink_configured（可观测不静默）
        #[arg(long = "action-webhook-allowed-host", value_name = "HOST")]
        action_webhook_allowed_host: Vec<String>,
        #[command(flatten)]
        ui_options: ui_options::UiOptions,
        /// Whether to mount the legacy Fuseki HTTP compatibility layer alongside `rena-apiserver`
        #[arg(long = "compat-fuseki", default_value_t = true, action = clap::ArgAction::Set)]
        compat_fuseki: bool,
        /// Repeatable plugin IDs to disable before gateway startup (fail-fast dependency check)
        #[arg(long = "disable-plugin", value_name = "ID")]
        disable_plugin: Vec<String>,
        /// Maximum active Living Ontology causal branches per dataset (`WP-P3-2`, >= 1)
        #[arg(long = "max-branches-per-dataset", default_value_t = 64)]
        #[cfg_attr(not(feature = "legacy-causal"), arg(hide = true))]
        max_branches_per_dataset: usize,
        /// Maximum active (`draft|verified|rehearsed|approved`) proposals per causal branch (`WP-P3-2`, >= 1)
        #[arg(long = "max-active-proposals-per-branch", default_value_t = 256)]
        #[cfg_attr(not(feature = "legacy-causal"), arg(hide = true))]
        max_active_proposals_per_branch: usize,
        /// Maximum causal Turtle/proposal payload bytes (`WP-P3-2`, >= 1, default 2 MiB)
        #[arg(long = "max-causal-payload-bytes", default_value_t = 2 * 1024 * 1024)]
        #[cfg_attr(not(feature = "legacy-causal"), arg(hide = true))]
        max_causal_payload_bytes: usize,
        /// Optional periodic background proposal GC interval in seconds (`0` = disabled by default)
        #[arg(long = "gc-interval-secs", default_value_t = 0)]
        gc_interval_secs: u64,
        /// Maximum HNSW cached index entries across datasets/graphs/fields (`#137 §8.B`, default: 64, env: RENA_HNSW_CACHE_MAX_ENTRIES)
        #[arg(long = "hnsw-cache-max-entries")]
        hnsw_cache_max_entries: Option<usize>,
        /// Maximum HNSW cached index estimated memory in MiB (`#137 §8.B`, default: 512, env: RENA_HNSW_CACHE_MAX_MB)
        #[arg(long = "hnsw-cache-max-mb")]
        hnsw_cache_max_mb: Option<usize>,
        /// Maximum in-memory dictionary string CLOCK cache size in MiB (`#148`, default: 64, env: RENA_DICT_CACHE_MAX_MB)
        #[arg(long = "dict-cache-max-mb")]
        dict_cache_max_mb: Option<usize>,
        /// Maximum in-memory node page CLOCK cache size in MiB (`#148`, default: 16, env: RENA_PAGE_CACHE_MAX_MB)
        #[arg(long = "page-cache-max-mb")]
        page_cache_max_mb: Option<usize>,
        /// Enable or disable IFA adjacency snapshot maintenance (`#148`, default: off for `rena serve`, env: RENA_STORAGE_IFA)
        #[arg(long = "storage-ifa", value_enum)]
        storage_ifa: Option<CliOnOff>,
        /// Enable or disable tiered cold index compression (`#154`, default: on, env: RENA_STORAGE_COLD_TIER)
        #[arg(long = "storage-cold-tier", value_enum)]
        storage_cold_tier: Option<CliOnOff>,
        /// Cold index region read mode (`#154`: auto|mmap|paged|in-memory, default: auto, env: RENA_COLD_READ_MODE)
        #[arg(long = "cold-read-mode", value_enum)]
        cold_read_mode: Option<CliColdReadMode>,
        /// Open-time v8 storage verification intensity (`#194`: fast|full, default: fast, env: RENA_STORAGE_VERIFY_ON_OPEN)
        #[arg(long = "storage-verify-on-open", value_enum)]
        verify_on_open: Option<CliVerifyOnOpenMode>,
        /// Runtime minor_freeze hot insert threshold (`#154`, default: 250000, `0` freezes only at checkpoint, env: RENA_COLD_FREEZE_THRESHOLD)
        #[arg(long = "cold-freeze-threshold")]
        cold_freeze_threshold: Option<usize>,
        /// ColdRegion::Paged 64-shard CLOCK page cache max budget in MiB (`#154`, default: 32, env: RENA_COLD_CACHE_MAX_MB)
        #[arg(long = "cold-cache-max-mb")]
        cold_cache_max_mb: Option<usize>,
        /// NodeStore forward_cache 64-shard CLOCK max budget in MiB (`#191`, default: 32, env: RENA_DICT_FORWARD_CACHE_MAX_MB)
        #[arg(long = "dict-forward-cache-max-mb")]
        dict_forward_cache_max_mb: Option<usize>,
        /// NodeStore str_index_cache 64-shard CLOCK max budget in MiB (`#191`, default: 16, env: RENA_DICT_STR_INDEX_CACHE_MAX_MB)
        #[arg(long = "dict-str-index-cache-max-mb")]
        dict_str_index_cache_max_mb: Option<usize>,
        /// NodeStore hot dict minor-freeze threshold (`#191`, default: 250000, 0 = checkpoint-only, env: RENA_DICT_FREEZE_THRESHOLD)
        #[arg(long = "dict-freeze-threshold")]
        dict_freeze_threshold: Option<usize>,
        /// Combined memory budget in MiB for `ec_cache + stats_cache + srl_rulesets_cache` (`#148`, default: 128, env: RENA_AUX_CACHE_MAX_MB)
        #[arg(long = "aux-cache-max-mb")]
        aux_cache_max_mb: Option<usize>,
        /// Global concurrent query memory pool budget in MiB (`#148`, default: 2048, `0` disables, env: RENA_GLOBAL_QUERY_MEMORY_MB)
        #[arg(long = "global-query-memory-mb")]
        global_query_memory_mb: Option<usize>,
        /// Unified process memory budget controller in MiB (`#192`, `>= 64`, `0` uses legacy defaults, env: RENA_MEMORY_BUDGET_MB)
        #[arg(long = "memory-budget-mb")]
        memory_budget_mb: Option<usize>,
        /// WAL accumulation byte threshold triggering automatic checkpoint in MiB (`#192`, default: 1024, `0` disables, env: RENA_WAL_CHECKPOINT_MB)
        #[arg(long = "wal-checkpoint-mb")]
        wal_checkpoint_mb: Option<usize>,
        /// ColdDenseSubjects (.rds) 64-shard page cache max budget in MiB (`#192`, default: 16, env: RENA_IFA_CACHE_MAX_MB)
        #[arg(long = "ifa-cache-max-mb")]
        ifa_cache_max_mb: Option<usize>,
        /// RDF 1.2 triple_term + .rtt/.rrx page cache max budget in MiB (`#192`, default: 16, env: RENA_RDF12_CACHE_MAX_MB)
        #[arg(long = "rdf12-cache-max-mb")]
        rdf12_cache_max_mb: Option<usize>,
        /// RDF 1.2 tt_hot runtime minor-freeze threshold (`#192`, default: 250000, `0` = checkpoint-only, env: RENA_RDF12_FREEZE_THRESHOLD)
        #[arg(long = "rdf12-freeze-threshold")]
        rdf12_freeze_threshold: Option<usize>,
    },
    /// 导入数据到 dataset（P0：解析并打印统计 JSON，批量事务/落盘留 P1）
    Load {
        /// Turtle 文件路径
        file: String,
        /// 目标 dataset 名
        #[arg(long, default_value = "default")]
        dataset: String,
    },
    /// v4..=v7 → v8 离线迁移（Issue `#194`/`#201`）：只读打开源目录，
    /// 写入新 v8 目录并对拍校验（支持 `--include-dynamic-datasets` 一并迁出混合动态子库与集群节点根容器）。
    /// **源目录不被修改**（回滚 = 继续用原目录 + 旧二进制）
    Migrate {
        /// 源目录（v4..=v7，或配合 --from-quiesced-cluster 迁移已停写 quiesced v6/v7 集群目录；只读打开，永不写入）
        #[arg(long)]
        from: String,
        /// v8 目标目录（必须不存在）
        #[arg(long)]
        to: String,
        /// 迁移已停写（quiesced）的 v6/v7 集群数据目录（含 superblock.dat 与 raft/{hard.dat,raft.log}）到 v8 集群格式
        #[arg(long, default_value_t = false)]
        #[cfg_attr(not(feature = "legacy-raft"), arg(hide = true))]
        from_quiesced_cluster: bool,
        /// 连同根目录下一级动态子库（或集群节点根容器下全部数据集）一并迁移到 v8
        #[arg(
            long = "include-dynamic-datasets",
            alias = "recursive",
            default_value_t = false
        )]
        include_dynamic_datasets: bool,
    },
    /// 从备份恢复（批 BV ADR-BV3/BV4：离线 PITR——RNBK 封套 → 标准单机
    /// dataset 目录，DiskDataset::open 可直开/后续可 serve）
    Restore {
        /// 备份文件路径（.rnbk 封套——rena backup 端点产物）
        #[arg(long)]
        backup: String,
        /// 恢复目标目录（应为空/新目录；产物 = 标准单机 dataset 目录）
        #[arg(long)]
        dir: String,
        /// PITR 恢复点（事务 txid 上界：≤ T 落、> T 丢弃；缺省 = 备份点全量；
        /// 不可超过备份点）
        #[arg(long)]
        txid: Option<u64>,
    },
    /// 初始化 Zero-IRI 世界示例目录与 5 分钟快速引导 (`DEC-002`)
    Init {
        /// 示例包名称（`narrative` / `supply-chain`）
        #[arg(default_value = "narrative")]
        pack: String,
        /// 目标输出目录（默认当前目录 `.`）
        #[arg(long, default_value = ".")]
        dir: String,
        /// 覆盖已存在文件
        #[arg(long)]
        force: bool,
    },
    /// Issue `#195`：离线有界内存极速装载，直出可自检 `v8` 冷段数据目录
    #[command(name = "bulk-load")]
    BulkLoad(bulk_load_cli::BulkLoadArgs),
}

mod init_cmd;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Serve {
            load,
            port,
            storage,
            dir,
            load_root,
            union_default_graph,
            dataset_name,
            union_default_graph_dynamic,
            auth,
            auth_file,
            auth_principal,
            auth_markings,
            acl_file,
            rate_limit,
            rate_limit_burst,
            tls_cert,
            tls_key,
            max_datasets,
            actions_file,
            oag_tools_file,
            embedding_provider,
            scorer_provider,
            reasoning,
            score_cache,
            score_cache_ttl_secs,
            score_cache_entries,
            slow_query_ms,
            max_query_ms,
            max_query_records,
            max_query_memory_mb,
            gsp_max_body_mb,
            cluster_init,
            cluster_node_id,
            cluster_peer,
            cluster_secret,
            backup_dir,
            agent_permissions,
            mcp_allowed_hosts,
            stream_kafka,
            vector_field,
            service_allowed_host,
            action_webhook_allowed_host,
            ui_options,
            compat_fuseki,
            disable_plugin,
            max_branches_per_dataset,
            max_active_proposals_per_branch,
            max_causal_payload_bytes,
            gc_interval_secs,
            hnsw_cache_max_entries,
            hnsw_cache_max_mb,
            dict_cache_max_mb,
            page_cache_max_mb,
            storage_ifa,
            storage_cold_tier,
            cold_read_mode,
            verify_on_open,
            cold_freeze_threshold,
            cold_cache_max_mb,
            dict_forward_cache_max_mb,
            dict_str_index_cache_max_mb,
            dict_freeze_threshold,
            aux_cache_max_mb,
            global_query_memory_mb,
            memory_budget_mb,
            wal_checkpoint_mb,
            ifa_cache_max_mb,
            rdf12_cache_max_mb,
            rdf12_freeze_threshold,
        } => {
            let hnsw_cache_max_entries =
                resolve_env_usize(hnsw_cache_max_entries, "RENA_HNSW_CACHE_MAX_ENTRIES", 64)?;
            let hnsw_cache_max_mb =
                resolve_env_usize(hnsw_cache_max_mb, "RENA_HNSW_CACHE_MAX_MB", 512)?;
            let memory_governance = resolve_memory_governance(CliMemoryInputs {
                memory_budget_mb,
                dict_cache_max_mb,
                page_cache_max_mb,
                storage_ifa,
                storage_cold_tier,
                cold_read_mode,
                verify_on_open,
                cold_freeze_threshold,
                cold_cache_max_mb,
                dict_forward_cache_max_mb,
                dict_str_index_cache_max_mb,
                dict_freeze_threshold,
                ifa_cache_max_mb,
                rdf12_cache_max_mb,
                rdf12_freeze_threshold,
                wal_checkpoint_mb,
                aux_cache_max_mb,
                global_query_memory_mb,
            })?;
            serve(
                load,
                port,
                storage,
                dir,
                load_root,
                union_default_graph,
                dataset_name,
                union_default_graph_dynamic,
                auth,
                auth_file,
                auth_principal,
                auth_markings,
                acl_file,
                rate_limit,
                rate_limit_burst,
                tls_cert.zip(tls_key),
                max_datasets,
                actions_file,
                oag_tools_file,
                embedding_provider,
                scorer_provider,
                reasoning,
                score_cache,
                score_cache_ttl_secs,
                score_cache_entries,
                slow_query_ms,
                max_query_ms,
                max_query_records,
                max_query_memory_mb,
                gsp_max_body_mb,
                cluster_init,
                cluster_node_id,
                cluster_peer,
                cluster_secret,
                backup_dir,
                agent_permissions,
                mcp_allowed_hosts,
                stream_kafka,
                vector_field,
                service_allowed_host,
                action_webhook_allowed_host,
                ui_options,
                compat_fuseki,
                disable_plugin,
                max_branches_per_dataset,
                max_active_proposals_per_branch,
                max_causal_payload_bytes,
                gc_interval_secs,
                hnsw_cache_max_entries,
                hnsw_cache_max_mb,
                memory_governance,
            )
            .await
        }
        Cmd::Load { file, dataset } => load_stats(&file, &dataset),
        Cmd::Migrate {
            from,
            to,
            from_quiesced_cluster,
            include_dynamic_datasets,
        } => migrate_cli::migrate_cmd(&from, &to, from_quiesced_cluster, include_dynamic_datasets),
        Cmd::Restore { backup, dir, txid } => restore_cmd(&backup, &dir, txid),
        Cmd::Init { pack, dir, force } => init_cmd::init_cmd(&pack, &dir, force),
        Cmd::BulkLoad(args) => bulk_load_cli::run_bulk_load(args),
    }
}

/// 按扩展名选解析器（.nt → N-Triples，其余 → Turtle），解析文件为 Quad 集合；
/// IO/解析失败向上传播（启动期致命错误，非控制流 panic）
fn parse_rdf_file(file: &str) -> Result<Vec<Quad>, Box<dyn Error>> {
    let data = std::fs::read(file)?;
    let quads = if file.ends_with(".nt") {
        NTriplesParser.parse(&data).collect::<Result<Vec<_>, _>>()?
    } else {
        TurtleParser.parse(&data).collect::<Result<Vec<_>, _>>()?
    };
    Ok(quads)
}

/// 启动时把 RDF 文件批量写入 dataset（泛型加载逻辑，memory/disk 两分支复用）
/// 批 BI（日志规范 L2）：装载完成结构化 INFO（quads/duration_ms 数值字段
/// ——替代原 eprintln 裸行，规范 §6.1 禁 println/eprintln 纪律）
fn load_into<D: Dataset>(ds: &D, file: &str) -> Result<(), Box<dyn Error>> {
    let start = std::time::Instant::now();
    let quads = parse_rdf_file(file)?;
    let n = quads.len();
    let mut tx = ds.begin_write()?;
    for q in &quads {
        tx.insert(q)?;
    }
    tx.commit()?;
    tracing::info!(
        file,
        quads = n,
        duration_ms = start.elapsed().as_secs_f64() * 1000.0,
        "数据装载完成"
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn serve(
    load: Option<String>,
    port: u16,
    storage: Storage,
    dir: Option<String>,
    load_root: Vec<String>,
    union_default_graph: Vec<String>,
    dataset_name: String,
    union_default_graph_dynamic: bool,
    auth: Vec<String>,
    auth_file: Option<String>,
    auth_principal: Vec<String>,
    auth_markings: Vec<String>,
    acl_file: Option<String>,
    rate_limit: Option<usize>,
    rate_limit_burst: Option<usize>,
    tls: Option<(String, String)>,
    max_datasets: Option<usize>,
    actions_file: Option<String>,
    oag_tools_file: Option<String>,
    embedding_provider: Vec<String>,
    scorer_provider: Vec<String>,
    reasoning: Option<CliReasoner>,
    score_cache: bool,
    score_cache_ttl_secs: u64,
    score_cache_entries: usize,
    slow_query_ms: u64,
    max_query_ms: u64,
    max_query_records: u64,
    max_query_memory_mb: u64,
    gsp_max_body_mb: u64,
    cluster_init: Option<String>,
    cluster_node_id: Option<u64>,
    cluster_peer: Vec<String>,
    cluster_secret: Option<String>,
    backup_dir: Option<String>,
    agent_permissions: Option<String>,
    mcp_allowed_hosts: Vec<String>,
    stream_kafka: Vec<String>,
    vector_field: Vec<String>,
    service_allowed_host: Vec<String>,
    action_webhook_allowed_host: Vec<String>,
    ui_options: ui_options::UiOptions,
    compat_fuseki: bool,
    disable_plugin: Vec<String>,
    max_branches_per_dataset: usize,
    max_active_proposals_per_branch: usize,
    max_causal_payload_bytes: usize,
    gc_interval_secs: u64,
    hnsw_cache_max_entries: usize,
    hnsw_cache_max_mb: usize,
    memory_governance: MemoryGovernanceOptions,
) -> Result<(), Box<dyn Error>> {
    let ui_public_origin = ui_options.prepare()?;
    // 批 AB（ADR-AB3）：--auth user:pass 解析（形态校验 fail-fast——缺冒号即拒，
    // 不静默当用户名）；空密码合法（value_delimiter 不用——密码可含冒号，
    // split_once 取首个冒号余下全为密码，与 rena-server 口径一致）
    let mut cred_pairs: Vec<(String, String)> = Vec::new();
    for c in &auth {
        let Some((u, p)) = c.split_once(':') else {
            return Err(format!("--auth 形态须为 USER:PASS（收到 {c:?}）").into());
        };
        if u.is_empty() {
            return Err(format!("--auth 用户名不可空（收到 {c:?}）").into());
        }
        cred_pairs.push((u.to_string(), p.to_string()));
    }
    // 批 AI（ADR-AI1）+ 批 AL（ADR-AL2）+ WP-P2-3a：--auth-file 支持
    // 2/3/4/5 段装载（`user:PHC`、`tenant:user:PHC`、`user:PHC:principal:profile`
    // 或 `tenant:user:PHC:principal:profile`；# 注释/空行跳过；PHC 无冒号
    // → 按段数区分形态，非 2..=5 段拒）；文件读盘在 CLI（库不触盘），租户
    // 白名单/PHC 校验在 rena-server（fail-fast）
    let mut hashed_triples: Vec<(String, String, String)> = Vec::new();
    let mut principal_profiles: Vec<(
        String,
        String,
        rena_fuseki::auth::AuthPrincipalKind,
        rena_fuseki::auth::AuthMcpProfile,
    )> = Vec::new();
    if let Some(path) = &auth_file {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("--auth-file 读取失败（{path}）：{e}"))?;
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // PHC 串（$argon2id$...）不含冒号 → 冒号段数无歧义
            let segs: Vec<&str> = line.split(':').collect();
            let (tenant, user, phc, maybe_profile) = match segs.as_slice() {
                [u, h] => (
                    rena_fuseki::auth::DEFAULT_TENANT.to_string(),
                    (*u).to_string(),
                    (*h).to_string(),
                    None,
                ),
                [t, u, h] => ((*t).to_string(), (*u).to_string(), (*h).to_string(), None),
                [u, h, p, m] => (
                    rena_fuseki::auth::DEFAULT_TENANT.to_string(),
                    (*u).to_string(),
                    (*h).to_string(),
                    Some((*p, *m)),
                ),
                [t, u, h, p, m] => (
                    (*t).to_string(),
                    (*u).to_string(),
                    (*h).to_string(),
                    Some((*p, *m)),
                ),
                _ => {
                    return Err(format!(
                        "--auth-file 第 {} 行形态须为 USER:HASH、TENANT:USER:HASH、USER:HASH:PRINCIPAL:PROFILE 或 TENANT:USER:HASH:PRINCIPAL:PROFILE（收到 {line:?}）",
                        i + 1
                    )
                    .into());
                }
            };
            if tenant.is_empty() || user.is_empty() {
                return Err(format!(
                    "--auth-file 第 {} 行租户/用户名不可空（收到 {line:?}）",
                    i + 1
                )
                .into());
            }
            if let Some((raw_kind, raw_profile)) = maybe_profile {
                let kind = rena_fuseki::auth::AuthPrincipalKind::parse(raw_kind).ok_or_else(|| {
                    format!(
                        "--auth-file 第 {} 行未知主体类别 {raw_kind:?}（支持 autonomous_agent/human_author/trusted_platform_proxy/system_admin）",
                        i + 1
                    )
                })?;
                let profile =
                    rena_fuseki::auth::AuthMcpProfile::parse(raw_profile).ok_or_else(|| {
                        format!(
                            "--auth-file 第 {} 行未知 /mcp 档案 {raw_profile:?}（支持 agent/author/admin）",
                            i + 1
                        )
                    })?;
                principal_profiles.push((tenant.clone(), user.clone(), kind, profile));
            }
            hashed_triples.push((tenant, user, phc));
        }
    }
    if !auth_principal.is_empty() && cred_pairs.is_empty() && hashed_triples.is_empty() {
        return Err("--auth-principal 需同时启用 --auth 或 --auth-file".into());
    }
    for spec in &auth_principal {
        let Some((lhs, rhs)) = spec.split_once('=') else {
            return Err(format!(
                "--auth-principal 形态须为 [TENANT:]USER=PRINCIPAL[:MAX_PROFILE]（收到 {spec:?}）"
            )
            .into());
        };
        let (tenant, user) = match lhs.split_once(':') {
            Some((t, u)) => (t.trim().to_string(), u.trim().to_string()),
            None => (
                rena_fuseki::auth::DEFAULT_TENANT.to_string(),
                lhs.trim().to_string(),
            ),
        };
        if tenant.is_empty() || user.is_empty() {
            return Err(format!("--auth-principal 租户/用户名不可空（收到 {spec:?}）").into());
        }
        let (kind_raw, profile_raw) = match rhs.split_once(':') {
            Some((p, m)) => (p.trim(), Some(m.trim())),
            None => (rhs.trim(), None),
        };
        let kind = rena_fuseki::auth::AuthPrincipalKind::parse(kind_raw)
            .ok_or_else(|| format!("--auth-principal 未知主体类别 {kind_raw:?}"))?;
        let profile = match profile_raw {
            Some(m) => rena_fuseki::auth::AuthMcpProfile::parse(m)
                .ok_or_else(|| format!("--auth-principal 未知 /mcp 档案 {m:?}"))?,
            None => kind.default_max_mcp_profile(),
        };
        principal_profiles.push((tenant, user, kind, profile));
    }
    if !auth_markings.is_empty() && cred_pairs.is_empty() && hashed_triples.is_empty() {
        return Err("--auth-markings 需同时启用 --auth 或 --auth-file".into());
    }
    let mut principal_markings = Vec::new();
    for spec in &auth_markings {
        let Some((lhs, rhs)) = spec.split_once('=') else {
            return Err(format!(
                "--auth-markings 形态须为 [TENANT:]USER=allow=M1,M2;deny=D1（收到 {spec:?}）"
            )
            .into());
        };
        let (tenant, user) = match lhs.split_once(':') {
            Some((t, u)) => (t.trim().to_string(), u.trim().to_string()),
            None => (
                rena_fuseki::auth::DEFAULT_TENANT.to_string(),
                lhs.trim().to_string(),
            ),
        };
        if tenant.is_empty() || user.is_empty() {
            return Err(format!("--auth-markings 租户/用户名不可空（收到 {spec:?}）").into());
        }
        let (allow_opt, deny) = rena_plugin_spi::parse_marking_header(rhs)
            .map_err(|e| format!("--auth-markings 非法值（收到 {spec:?}）：{e}"))?;
        principal_markings.push((tenant, user, allow_opt.unwrap_or_default(), deny));
    }
    let mut auth_users = rena_server::BasicAuthUsers::from_pairs(&cred_pairs);
    if !hashed_triples.is_empty() {
        auth_users = auth_users.with_hashed_triples(&hashed_triples)?;
    }
    if !principal_profiles.is_empty() {
        auth_users = auth_users.with_principal_profiles(&principal_profiles)?;
    }
    if !principal_markings.is_empty() {
        auth_users = auth_users.with_principal_markings(&principal_markings)?;
    }
    let auth_policy: Option<std::sync::Arc<dyn rena_fuseki::auth::AuthPolicy>> =
        if auth_users.is_empty() {
            None
        } else {
            Some(std::sync::Arc::new(auth_users))
        };
    // 批 AI（ADR-AI2）：--acl-file 装载（读盘在 CLI、解析在 rena-server
    // DatasetAcl——任一行非法整体拒）；ACL 以认证身份为键 → 无认证面时
    // fail-fast（不静默装出一个全 403 的服务，M-2 装配期校验）
    let mut acl_raw_text: Option<String> = None;
    let acl_policy: Option<std::sync::Arc<dyn rena_fuseki::auth::AclPolicy>> = match &acl_file {
        Some(path) => {
            if auth_policy.is_none() {
                return Err(
                    "--acl-file 需同时启用 --auth 或 --auth-file（ACL 以认证身份为键）".into(),
                );
            }
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("--acl-file 读取失败（{path}）：{e}"))?;
            let acl = rena_server::DatasetAcl::parse(&text)
                .map_err(|e| format!("--acl-file 规则表非法（{path}）：{e}"))?;
            acl_raw_text = Some(text);
            Some(std::sync::Arc::new(acl))
        }
        None => None,
    };
    // 批 AL（ADR-AL1）：--rate-limit 装配（缺省不传 = 禁用零破坏；burst
    // 缺省 = N——单窗退化形态；构造校验 fail-fast 在 RateLimiter）
    let rate_policy: Option<std::sync::Arc<dyn rena_fuseki::rate_limit::RateLimitPolicy>> =
        match rate_limit {
            None => None,
            Some(n) => {
                let b = rate_limit_burst.unwrap_or(n);
                Some(std::sync::Arc::new(rena_server::RateLimiter::per_minute(
                    n, b,
                )?))
            }
        };
    // 批 AO（ADR-AO1）：--actions-file 装载（读盘在 CLI、解析/编译/注册在
    // rena-fuseki action_http——任一 ActionType 非法整体拒，fail-fast 不静默
    // 降级；M-2 同族：装配/校验全部完成后再 bind 端口）
    // 批 CE（P3 #11）：webhook 出站 sink——配置了 --action-webhook-allowed-host
    // 才挂生产 HTTP 投递（白名单空 = loopback only；未挂 = 声明面记审计
    // no_sink_configured 可观测不静默）
    let webhook_sink: Option<std::sync::Arc<rena_fuseki::action_http::HttpSideEffectSink>> =
        if actions_file.is_some() {
            Some(std::sync::Arc::new(
                rena_fuseki::action_http::HttpSideEffectSink::new(
                    rena_fuseki::action_http::WebhookAllowedHosts::from_hosts(
                        action_webhook_allowed_host.clone(),
                    ),
                ),
            ))
        } else {
            None
        };
    let action_mount: Option<std::sync::Arc<rena_fuseki::action_http::ActionMount>> =
        match &actions_file {
            Some(path) => {
                let mut m =
                    rena_fuseki::action_http::load_actions_file(std::path::Path::new(path))?;
                if let Some(sink) = &webhook_sink {
                    m = m.with_webhook_sink(sink.clone());
                }
                Some(std::sync::Arc::new(m))
            }
            None => None,
        };
    // 批 AP（ADR-AP2）：--oag-tools-file 装载（读盘在 CLI、解析/编译/注册在
    // rena-fuseki oag_tools_http——任一工具定义非法整体拒，fail-fast 不静默
    // 降级；M-2 同族）。tools 面的 Logic/Action 分派经 mount.action 引用
    // --actions-file 同源 ActionMount（无 action 面 → Logic/Action 调用 404）
    let oag_tools_mount: Option<std::sync::Arc<rena_fuseki::oag_tools_http::OagToolsMount>> =
        match &oag_tools_file {
            Some(path) => Some(std::sync::Arc::new(
                rena_fuseki::oag_tools_http::OagToolsMount {
                    tools: std::sync::Arc::new(rena_fuseki::oag_tools_http::load_oag_tools_file(
                        std::path::Path::new(path),
                    )?),
                    action: action_mount.clone(),
                },
            )),
            None => None,
        };
    // 批 AR（ADR-AR3）：neurosym HTTP provider 装配（--embedding-provider/
    // --scorer-provider → NeurosymRegistry → NeurosymMount；任一 SPEC 非法
    // 即启动报错退出——fail-fast 不静默，M-2 同族：装配完成后才 bind 端口）
    let neurosym_mount: Option<std::sync::Arc<rena_fuseki::neurosym_http::NeurosymMount>> =
        build_neurosym_mount(
            &embedding_provider,
            &scorer_provider,
            score_cache,
            score_cache_ttl_secs,
            score_cache_entries,
        )?;
    // 批 BW（ADR-BW4）：--agent-permissions 装载（读盘在 CLI、解析在
    // rena-oag permission——任一行非法整体拒，fail-fast 不静默降级；
    // --acl-file 先例同族：装配/校验全部完成后再 bind 端口）
    let agent_perms: Option<std::sync::Arc<rena_oag::permission::AgentPermissions>> =
        match &agent_permissions {
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("--agent-permissions 读取失败（{path}）：{e}"))?;
                let perms = rena_oag::permission::parse_permissions(&text)
                    .map_err(|e| format!("--agent-permissions 规则表非法（{path}）：{e}"))?;
                Some(std::sync::Arc::new(perms))
            }
            None => None,
        };
    // 批 AV（ADR-AV3）：--reasoning → ReasonerConfig 转换（薄壳透传）
    let reasoning_config: Option<rena_fuseki::state::ReasonerConfig> = match reasoning {
        Some(CliReasoner::OwlRl) => Some(rena_fuseki::state::ReasonerConfig::OwlRl),
        Some(CliReasoner::Rdfs) => Some(rena_fuseki::state::ReasonerConfig::Rdfs),
        Some(CliReasoner::OwlEl) => Some(rena_fuseki::state::ReasonerConfig::OwlEl),
        Some(CliReasoner::OwlQl) => Some(rena_fuseki::state::ReasonerConfig::OwlQl),
        None => None,
    };
    // 批 H T6（ADR-H6）：tracing-subscriber fmt 层装配——库（rena-fuseki）
    // 只挂 span/记账宏，subscriber init 是二进制职责（库/二进制分离）；
    // RUST_LOG env filter（缺省 info），serve 每进程仅一次调用。
    // 批 BI（日志规范 §6/ADR-BI5）：writer 显式钉 stderr——fmt 缺省 stdout，
    // 与服务端日志惯例（PostgreSQL/MySQL 均 stderr）及既有 eprintln 监听行
    // 的通道保持一致；ANSI 色码跟随「stderr 是否终端」——交互终端保留颜色
    // 可读性，重定向/docker logs 落盘自动关闭（实跑冒烟发现的色码污染修复）
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    // 批 H T3（ADR-H3②④）：LOAD 白名单根解析 + fail-fast 校验（M-2 同族：
    // 装配/校验全部完成后再 bind 端口，非法根不先占端口）
    let load_roots = resolve_load_roots(&load_root)?;
    // 批 I T2（ADR-I1）：unionDefaultGraph 开关集收集（透传——SSOT 在
    // AppState.union_default_graphs，CLI 薄壳不做语义判断）
    let union_default_graphs: HashSet<String> = union_default_graph.into_iter().collect();
    if max_branches_per_dataset == 0
        || max_active_proposals_per_branch == 0
        || max_causal_payload_bytes == 0
    {
        return Err(
            "--max-branches-per-dataset, --max-active-proposals-per-branch, and --max-causal-payload-bytes must all be >= 1"
                .into(),
        );
    }
    let apiserver_options = apiserver_wiring::ApiServerWiringOptions {
        compat_fuseki,
        disable_plugins: disable_plugin,
        acl_raw_text,
        mcp_allowed_hosts: mcp_allowed_hosts.clone(),
        max_branches_per_dataset,
        max_active_proposals_per_branch,
        max_causal_payload_bytes,
        gc_interval_secs,
    };
    // 批 BU（ADR-BU5/BU7）：集群分支——disk + --cluster-init 单态化
    // D=RaftDataset（dataset 粒度 Raft 组；opt-in `legacy-raft`，默认关闭）
    #[cfg(feature = "legacy-raft")]
    if let Some(init) = &cluster_init {
        let dir = dir
            .clone()
            .ok_or("集群模式（--cluster-init）需要 --storage disk + --dir <PATH>")?;
        let node_id = cluster_node_id.ok_or("--cluster-init 需要 --cluster-node-id")?;
        let node = rena_server::cluster::parse_cluster_args_with_options(
            init,
            node_id,
            &cluster_peer,
            cluster_secret.as_deref().unwrap_or(""),
            std::path::Path::new(&dir),
            memory_governance.disk_options(),
        )?;
        let root = std::path::PathBuf::from(&dir);
        // 静态注册库 + 动态库重注册（目录扫描同 disk 分支——S1 自包含：
        // 组状态随目录走，重开 = 恢复）
        let mut datasets: HashMap<String, rena_server::cluster::RaftDataset> = HashMap::new();
        let mut scan: Vec<String> = vec![dataset_name.clone()];
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut names: Vec<String> = entries
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| {
                    n != &dataset_name
                        && rena_fuseki::admin_dataset_name_valid(n)
                        && root.join(n).join("superblock.dat").is_file()
                        && (root.join(n).join("raft").is_dir()
                            || DiskDataset::probe_storage_format_readonly(&root.join(n), 1)
                                .ok()
                                .flatten()
                                == Some(rena_storage::v8::SUPER_FMT_VERSION_V8))
                })
                .collect();
            names.sort();
            scan.extend(names);
        }
        let mut auto_union: HashSet<String> = HashSet::new();
        for n in &scan {
            match node.open_dataset(n, 1) {
                Ok(rd) => {
                    if let Some((union, deleted)) = rd.inner_dynamic_meta() {
                        if deleted {
                            tracing::info!(ds = %n, "跳过已删动态库（墓碑标记）");
                            continue;
                        }
                        if union {
                            auto_union.insert(n.clone());
                        }
                    }
                    tracing::info!(ds = %n, "集群 dataset 组打开（Raft 恢复中）");
                    datasets.insert(n.clone(), rd);
                }
                Err(e) => {
                    tracing::error!(ds = %n, error = %e, "集群 dataset 组打开失败（跳过）");
                }
            }
        }
        let _ = &mut auto_union;
        let node_arc = std::sync::Arc::new(node);
        let factory_node = std::sync::Arc::clone(&node_arc);
        let factory: rena_fuseki::state::DatasetFactory<rena_server::cluster::RaftDataset> =
            std::sync::Arc::new(move |db_type: &str, name: &str| {
                if db_type != "rena-disk" {
                    return Err(format!(
                        "集群模式仅接受 rena-disk（收到 {db_type}）——单进程单引擎（ADR-H1）"
                    ));
                }
                factory_node
                    .open_dataset(name, 1)
                    .map_err(|e| format!("集群动态建库失败（{name}）：{e}"))
            });
        let sink: std::sync::Arc<dyn rena_fuseki::cluster_http::ClusterMessageSink> =
            node_arc.clone();
        let mut udbg = union_default_graphs.clone();
        udbg.extend(auto_union.iter().cloned());
        return serve_with_admin(
            datasets,
            dataset_name.clone(),
            Some("rena-disk".to_string()),
            port,
            format!("storage=disk+cluster, dir={dir}, node={node_id}, dataset={dataset_name}"),
            load_roots,
            udbg,
            Some(factory),
            union_default_graph_dynamic,
            auth_policy.clone(),
            max_datasets,
            acl_policy.clone(),
            rate_policy.clone(),
            tls.clone(),
            action_mount.clone(),
            oag_tools_mount.clone(),
            neurosym_mount.clone(),
            reasoning_config,
            slow_query_ms,
            max_query_ms,
            max_query_records,
            max_query_memory_mb,
            gsp_max_body_mb,
            Some(sink),
            backup_dir.clone(),
            agent_perms.clone(),
            mcp_allowed_hosts.clone(),
            stream_kafka.clone(),
            vector_field.clone(),
            service_allowed_host.clone(),
            ui_public_origin.clone(),
            apiserver_options.clone(),
            hnsw_cache_max_entries,
            hnsw_cache_max_mb,
            memory_governance,
        )
        .await;
    }
    #[cfg(not(feature = "legacy-raft"))]
    if cluster_init.is_some()
        || cluster_node_id.is_some()
        || !cluster_peer.is_empty()
        || cluster_secret.is_some()
    {
        return Err(
            "集群模式（--cluster-init / --cluster-node-id / --cluster-peer / --cluster-secret）需要启用 legacy-raft feature 重新编译（--features legacy-raft），或使用企业版集群发行版"
                .into(),
        );
    }

    // 批 H T1（ADR-H1）：单进程单引擎类型——memory/disk 两分支各自单态化 build_router_with_config。
    // M-2：装配/校验全部完成后再 bind 端口（非法参数不先占端口）。
    match storage {
        Storage::Memory => {
            let ds = MemoryDataset::new(1); // P0：单租户 tenant=1
            if let Some(f) = &load {
                load_into(&ds, f)?;
            }
            let mut datasets = HashMap::new();
            datasets.insert(dataset_name.clone(), ds);
            // 批 AA（ADR-AA2）：动态建库工厂——memory 进程仅接受 dbType=rena-mem
            //（单进程单引擎 ADR-H1，不静默错语义；批 BQ 起自有引擎名）
            let factory = Arc::new(
                move |db_type: &str, _name: &str| -> Result<MemoryDataset, String> {
                    if db_type != "rena-mem" {
                        return Err(format!(
                            "本进程引擎为 memory，dbType 仅接受 rena-mem（收到 {db_type}）——                             单进程单引擎（ADR-H1）"
                        ));
                    }
                    Ok(MemoryDataset::new(1)) // P0：单租户 tenant=1
                },
            );
            serve_with_admin(
                datasets,
                dataset_name.clone(),
                Some("rena-mem".to_string()),
                port,
                format!("storage=memory, dataset={dataset_name}"),
                load_roots,
                union_default_graphs,
                Some(factory),
                union_default_graph_dynamic,
                auth_policy.clone(),
                max_datasets,
                acl_policy.clone(),
                rate_policy.clone(),
                tls.clone(),
                action_mount.clone(),
                oag_tools_mount.clone(),
                neurosym_mount.clone(),
                reasoning_config,
                slow_query_ms,
                max_query_ms,
                max_query_records,
                max_query_memory_mb,
                gsp_max_body_mb,
                None,
                backup_dir.clone(),
                agent_perms.clone(),
                mcp_allowed_hosts.clone(),
                stream_kafka.clone(),
                vector_field.clone(),
                service_allowed_host.clone(),
                ui_public_origin.clone(),
                apiserver_options.clone(),
                hnsw_cache_max_entries,
                hnsw_cache_max_mb,
                memory_governance,
            )
            .await
        }
        Storage::Disk => {
            // required_if_eq 已在解析期拦截；运行时兜底保留（二选一以编译器为准）
            let dir = dir.ok_or("--storage disk 需要 --dir <PATH>")?;
            let disk_options = memory_governance.disk_options();
            let ds = DiskDataset::open_with_options(std::path::Path::new(&dir), 1, disk_options)?;
            let mut datasets = HashMap::new();
            let mut auto_union: HashSet<String> = HashSet::new();
            if load.is_none()
                && ds
                    .read_dynamic_meta()
                    .map(|(_, deleted)| deleted)
                    .unwrap_or(false)
            {
                tracing::info!(ds = %dataset_name, "跳过已删默认库（墓碑标记）");
            } else {
                if let Some(f) = &load {
                    load_into(&ds, f)?;
                }
                if let Some((true, false)) = ds.read_dynamic_meta() {
                    auto_union.insert(dataset_name.clone());
                }
                datasets.insert(dataset_name.clone(), ds);
            }
            // 批 BJ（ADR-BJ5，工单 R4）：动态库自动重注册——重启扫描 --dir
            // 子目录（superblock.dat 在 = rena 数据目录；名字白名单同动态建库
            // 口径），跳过静态注册名与删除墓碑，union 开关从元数据恢复。
            // 旧形态：动态库重启后 404 须人工 POST /$/datasets 重注册
            //（工单 R4①——多库生产形态重启即断服）。
            if let Ok(entries) = std::fs::read_dir(std::path::Path::new(&dir)) {
                let mut names: Vec<String> = entries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| n != &dataset_name && rena_fuseki::admin_dataset_name_valid(n))
                    .filter(|n| {
                        std::path::Path::new(&dir)
                            .join(n)
                            .join("superblock.dat")
                            .exists()
                    })
                    .collect();
                names.sort();
                for n in names {
                    match DiskDataset::open_with_options(
                        &std::path::Path::new(&dir).join(&n),
                        1,
                        disk_options,
                    ) {
                        Ok(d) => {
                            let union = d
                                .read_dynamic_meta()
                                .map(|(u, deleted)| !deleted && u)
                                .unwrap_or(false);
                            let deleted = d
                                .read_dynamic_meta()
                                .map(|(_, deleted)| deleted)
                                .unwrap_or(false);
                            if deleted {
                                tracing::info!(ds = %n, "跳过已删动态库（墓碑标记）");
                                continue;
                            }
                            if union {
                                auto_union.insert(n.clone());
                            }
                            tracing::info!(ds = %n, union, "动态库自动重注册（重启恢复）");
                            datasets.insert(n, d);
                        }
                        Err(e) => {
                            // 单库损坏不阻断其余库启动（隔离面）；错误留档排障
                            tracing::error!(ds = %n, error = %e, "动态库重开失败（跳过）");
                        }
                    }
                }
            }
            let auto_union = auto_union;
            // 批 AA（ADR-AA2）：动态建库工厂——disk 进程仅接受 dbType=rena-disk，
            // 动态库落 --dir 下按库名子目录（dbName 白名单拒路径穿越，routes.rs）
            //（批 BQ 起自有引擎名，弃 tdb2 借词）
            let mut union_default_graphs = union_default_graphs;
            union_default_graphs.extend(auto_union.iter().cloned());
            let dir_clone = dir.clone();
            let default_name_clone = dataset_name.clone();
            let factory = Arc::new(
                move |db_type: &str, name: &str| -> Result<DiskDataset, String> {
                    if db_type != "rena-disk" {
                        return Err(format!(
                            "本进程引擎为 disk，dbType 仅接受 rena-disk（收到 {db_type}）——                             单进程单引擎（ADR-H1）"
                        ));
                    }
                    let ds_path = if name == default_name_clone {
                        std::path::PathBuf::from(&dir_clone)
                    } else {
                        std::path::Path::new(&dir_clone).join(name)
                    };
                    DiskDataset::open_with_options(
                        &ds_path,
                        1, // P0：单租户 tenant=1
                        disk_options,
                    )
                    .map_err(|e| format!("动态 disk dataset 构造失败（{name}）：{e}"))
                },
            );
            serve_with_admin(
                datasets,
                dataset_name.clone(),
                Some("rena-disk".to_string()),
                port,
                format!("storage=disk, dir={dir}, dataset={dataset_name}"),
                load_roots,
                union_default_graphs,
                Some(factory),
                union_default_graph_dynamic,
                auth_policy.clone(),
                max_datasets,
                acl_policy.clone(),
                rate_policy.clone(),
                tls.clone(),
                action_mount.clone(),
                oag_tools_mount.clone(),
                neurosym_mount.clone(),
                reasoning_config,
                slow_query_ms,
                max_query_ms,
                max_query_records,
                max_query_memory_mb,
                gsp_max_body_mb,
                None,
                backup_dir,
                agent_perms,
                mcp_allowed_hosts,
                stream_kafka,
                vector_field,
                service_allowed_host,
                ui_public_origin,
                apiserver_options,
                hnsw_cache_max_entries,
                hnsw_cache_max_mb,
                memory_governance,
            )
            .await
        }
    }
}

/// 批 AR（ADR-AR3）：provider SPEC 解析——`NAME=ENDPOINT[,DIM=N][,MAXBATCH=B]
/// [,TIMEOUTMS=T]`（键大小写不敏感；未知键拒绝不静默忽略）。version 固定 1
///（v2 无版本配置面——模型切换经重注册覆盖〔Jena 同名覆盖语义〕，version
/// bump 归 v3 配置面）。`need_dim`：embedding provider 必填 DIM（部署期配置
/// 铁律——禁止运行时探测，深查 §2.1/§2.2）；scorer 不适用（None）
/// 批 CE Wave 2b（P3 #14）：`--vector-field IRI:DIM` 解析——rsplit_once(':')
/// 切维度段（IRI 自带 `https:` 冒号不误切）；非法形态 fail-fast（启动期暴露）
fn parse_vector_fields(specs: &[String]) -> Vec<(String, usize)> {
    specs
        .iter()
        .map(|s| {
            let (iri, dim) = s
                .rsplit_once(':')
                .unwrap_or_else(|| panic!("--vector-field 形态须为 IRI:DIM: {s}"));
            let dim: usize = dim
                .parse()
                .unwrap_or_else(|_| panic!("--vector-field DIM 非正整数: {s}"));
            if dim == 0 {
                panic!("--vector-field DIM 须 ≥1: {s}");
            }
            (iri.to_string(), dim)
        })
        .collect()
}

fn parse_provider_spec(
    spec: &str,
    need_dim: bool,
) -> Result<rena_neurosym::registry::ModelEntry, Box<dyn Error>> {
    let parts: Vec<&str> = spec.split(',').collect();
    let Some((name, endpoint)) = parts[0].split_once('=') else {
        return Err(format!(
            "provider SPEC 形态须为 NAME=ENDPOINT[,DIM=N][,MAXBATCH=B][,TIMEOUTMS=T]（收到 {spec:?}）"
        )
        .into());
    };
    if name.is_empty() || endpoint.is_empty() {
        return Err(format!("provider SPEC 的 NAME/ENDPOINT 不可空（收到 {spec:?}）").into());
    }
    // endpoint 协议白名单先行（SSRF 防护——注册入口还有同校验，此处 CLI
    // fail-fast 更早暴露）
    rena_neurosym::registry::validate_endpoint(endpoint)
        .map_err(|e| format!("--embedding/--scorer-provider endpoint 非法（{spec:?}）：{e}"))?;
    let mut dim: Option<u16> = None;
    let mut max_batch: u16 = 32;
    let mut timeout_ms: u32 = 30_000;
    for part in &parts[1..] {
        let (k, v) = part
            .split_once('=')
            .ok_or_else(|| format!("provider SPEC 选项形态须为 KEY=VALUE（收到 {part:?}）"))?;
        match k.to_ascii_uppercase().as_str() {
            "DIM" => {
                dim = Some(
                    v.parse()
                        .map_err(|_| format!("DIM 须为整数（收到 {v:?}）——dim 部署期配置铁律"))?,
                )
            }
            "MAXBATCH" => {
                max_batch = v
                    .parse()
                    .map_err(|_| format!("MAXBATCH 须为整数（收到 {v:?}）"))?
            }
            "TIMEOUTMS" => {
                timeout_ms = v
                    .parse()
                    .map_err(|_| format!("TIMEOUTMS 须为整数（收到 {v:?}）"))?
            }
            other => {
                return Err(format!(
                    "provider SPEC 未知键 {other:?}（仅 DIM/MAXBATCH/TIMEOUTMS，收到 {spec:?}）"
                )
                .into());
            }
        }
    }
    if need_dim && dim.is_none() {
        return Err(format!(
            "embedding provider 必填 DIM（收到 {spec:?}）——dim 是注册声明元数据，\
             禁止运行时探测（深查 §2.1 langchain4j 缺陷修正）"
        )
        .into());
    }
    Ok(rena_neurosym::registry::ModelEntry {
        name: name.to_string(),
        kind: rena_neurosym::registry::ProviderKind::Http,
        endpoint: endpoint.to_string(),
        dim,
        max_batch,
        timeout_ms,
        version: 1,
    })
}

/// 批 AR（ADR-AR3）：--embedding-provider/--scorer-provider → NeurosymMount
/// 装配（注册进 NeurosymRegistry + with_neurosym 注入 AppState 经
/// build_router_full_with_neurosym）。key 双通道：CLI 恒走 env 兜底臂
///（key 参数 None → provider 内读 `RENA_PROVIDER_KEY_{NAME}`——env 逻辑
/// 单源在 provider，CLI 不重复实现）；has_key() 回填 key_configured（管理
/// 端点 redacted|unset 可见性）。两列表皆空 → None（零破坏默认）
#[allow(clippy::too_many_arguments)]
fn build_neurosym_mount(
    embedding_specs: &[String],
    scorer_specs: &[String],
    score_cache: bool,
    score_cache_ttl_secs: u64,
    score_cache_entries: usize,
) -> Result<Option<std::sync::Arc<rena_fuseki::neurosym_http::NeurosymMount>>, Box<dyn Error>> {
    if embedding_specs.is_empty() && scorer_specs.is_empty() {
        return Ok(None);
    }
    let mut reg = rena_neurosym::registry::NeurosymRegistry::new();
    let mut key_configured: HashSet<String> = HashSet::new();
    for spec in embedding_specs {
        let entry = parse_provider_spec(spec, true)?;
        // key 双通道 env 兜底臂（构造器参数 None——env 读取在 provider 内单源）
        let provider =
            rena_neurosym::provider_http::HttpEmbeddingProvider::new(entry.clone(), None);
        if provider.has_key() {
            key_configured.insert(entry.model_id());
        }
        reg.register_provider(entry, std::sync::Arc::new(provider))
            .map_err(|e| format!("--embedding-provider 注册失败（{spec:?}）：{e}"))?;
    }
    // 打分缓存共享池（批 AU 装配归口 ADR-AU1）：--score-cache 时全部 scorer
    // 经 CachedScorer wrap（池内按模型键隔离——多 scorer 共池安全）
    let cache = score_cache.then(|| {
        std::sync::Arc::new(rena_neurosym::cache::ScoreCache::with_limits(
            std::time::Duration::from_secs(score_cache_ttl_secs.max(1)),
            score_cache_entries,
        ))
    });
    // 批 BC（ADR-BC3）：首 scorer 的缓存计数器 → analyze 探针（多 scorer 各自
    // 计数，探针取首个——多模型命中率细分归后续按需）
    let mut all_counters: Vec<(String, std::sync::Arc<rena_neurosym::cache::CacheCounters>)> =
        Vec::new();
    for spec in scorer_specs {
        let entry = parse_provider_spec(spec, false)?;
        let scorer = rena_neurosym::provider_http::HttpScorer::new(entry.clone(), None);
        if scorer.has_key() {
            key_configured.insert(entry.model_id());
        }
        let boxed: std::sync::Arc<dyn rena_neurosym::scorer::NeuralScorer> =
            std::sync::Arc::new(scorer);
        let wrapped = match &cache {
            Some(c) => {
                let (s, counters) =
                    rena_neurosym::cache::CachedScorer::new_with_counters(boxed, c.clone());
                all_counters.push((entry.model_id(), counters));
                std::sync::Arc::new(s) as std::sync::Arc<dyn rena_neurosym::scorer::NeuralScorer>
            }
            None => boxed,
        };
        reg.register_scorer(entry, wrapped)
            .map_err(|e| format!("--scorer-provider 注册失败（{spec:?}）：{e}"))?;
    }
    let mut mount = rena_fuseki::neurosym_http::NeurosymMount::new(std::sync::Arc::new(reg))
        .with_key_configured(key_configured);
    // 批 BC/BD（ADR-BD3）：缓存探针注入（--score-cache 且有 scorer 时——
    // 按模型列表细分）
    if !all_counters.is_empty() {
        let counters: Vec<(String, std::sync::Arc<rena_neurosym::cache::CacheCounters>)> =
            all_counters;
        mount = mount.with_cache_probe(std::sync::Arc::new(move || {
            counters
                .iter()
                .map(|(m, c)| (m.clone(), c.hits(), c.misses()))
                .collect()
        }));
    }
    Ok(Some(std::sync::Arc::new(mount)))
}

/// 合并 --load-root（可重复）与 RENA_LOAD_ROOTS env（`;` 分隔，Windows 路径
/// 分隔兼容），逐根 canonicalize——不存在/不可读即启动报错退出
/// （fail-fast 不静默，ADR-H3②；库内 normalize_root 对 canonicalize 失败的
/// 根直接丢弃——批 H 终审 M-1 真 fail-closed，是第二道防线，此处为第一道）
fn resolve_load_roots(cli_roots: &[String]) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let mut roots: Vec<String> = cli_roots.to_vec();
    if let Ok(env_roots) = std::env::var("RENA_LOAD_ROOTS") {
        roots.extend(
            env_roots
                .split(';')
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        );
    }
    let mut out = Vec::with_capacity(roots.len());
    for r in roots {
        let canon = std::fs::canonicalize(&r)
            .map_err(|e| format!("--load-root 根不存在或不可读：{r}（{e}）"))?;
        out.push(canon);
    }
    Ok(out)
}

fn resolve_env_usize(
    cli_val: Option<usize>,
    env_name: &str,
    default: usize,
) -> Result<usize, Box<dyn Error>> {
    Ok(resolve_opt_env_usize(cli_val, env_name)?.unwrap_or(default))
}

fn resolve_opt_env_usize(
    cli_val: Option<usize>,
    env_name: &str,
) -> Result<Option<usize>, Box<dyn Error>> {
    if let Some(v) = cli_val {
        return Ok(Some(v));
    }
    match std::env::var(env_name) {
        Ok(raw) if !raw.trim().is_empty() => {
            Ok(Some(raw.trim().parse::<usize>().map_err(|e| {
                format!("环境变量 {env_name} 非法整数 `{raw}`：{e}")
            })?))
        }
        _ => Ok(None),
    }
}

fn resolve_env_on_off(
    cli_val: Option<CliOnOff>,
    env_name: &str,
    default: bool,
) -> Result<bool, Box<dyn Error>> {
    if let Some(v) = cli_val {
        return Ok(matches!(v, CliOnOff::On));
    }
    match std::env::var(env_name) {
        Ok(raw) if !raw.trim().is_empty() => match raw.trim().to_ascii_lowercase().as_str() {
            "on" | "true" | "1" => Ok(true),
            "off" | "false" | "0" => Ok(false),
            other => Err(format!("环境变量 {env_name} 非法取值 `{other}`（仅支持 on|off）").into()),
        },
        _ => Ok(default),
    }
}

fn resolve_env_cold_read_mode(
    cli_val: Option<CliColdReadMode>,
    env_name: &str,
    default: rena_storage::ColdReadMode,
) -> Result<rena_storage::ColdReadMode, Box<dyn Error>> {
    if let Some(v) = cli_val {
        return Ok(v.into());
    }
    match std::env::var(env_name) {
        Ok(raw) if !raw.trim().is_empty() => rena_storage::ColdReadMode::parse_str(&raw)
            .ok_or_else(|| {
                format!(
                    "环境变量 {env_name} 非法取值 `{}`（仅支持 auto|mmap|paged|in-memory）",
                    raw.trim()
                )
                .into()
            }),
        _ => Ok(default),
    }
}

fn resolve_env_verify_on_open(
    cli_val: Option<CliVerifyOnOpenMode>,
    env_name: &str,
    default: rena_storage::VerifyOnOpenMode,
) -> Result<rena_storage::VerifyOnOpenMode, Box<dyn Error>> {
    if let Some(v) = cli_val {
        return Ok(v.into());
    }
    match std::env::var(env_name) {
        Ok(raw) if !raw.trim().is_empty() => rena_storage::VerifyOnOpenMode::parse_str(&raw)
            .ok_or_else(|| {
                format!(
                    "环境变量 {env_name} 非法取值 `{}`（仅支持 fast|full）",
                    raw.trim()
                )
                .into()
            }),
        _ => Ok(default),
    }
}

fn resolve_memory_governance(
    inputs: CliMemoryInputs,
) -> Result<MemoryGovernanceOptions, Box<dyn Error>> {
    let plan = rena_storage::MemoryBudgetPlan::resolve(rena_storage::MemoryBudgetOverrides {
        memory_budget_mb: resolve_opt_env_usize(inputs.memory_budget_mb, "RENA_MEMORY_BUDGET_MB")?,
        global_query_memory_mb: resolve_opt_env_usize(
            inputs.global_query_memory_mb,
            "RENA_GLOBAL_QUERY_MEMORY_MB",
        )?,
        dict_cache_max_mb: resolve_opt_env_usize(
            inputs.dict_cache_max_mb,
            "RENA_DICT_CACHE_MAX_MB",
        )?,
        dict_forward_cache_max_mb: resolve_opt_env_usize(
            inputs.dict_forward_cache_max_mb,
            "RENA_DICT_FORWARD_CACHE_MAX_MB",
        )?,
        cold_cache_max_mb: resolve_opt_env_usize(
            inputs.cold_cache_max_mb,
            "RENA_COLD_CACHE_MAX_MB",
        )?,
        aux_cache_max_mb: resolve_opt_env_usize(inputs.aux_cache_max_mb, "RENA_AUX_CACHE_MAX_MB")?,
        dict_str_index_cache_max_mb: resolve_opt_env_usize(
            inputs.dict_str_index_cache_max_mb,
            "RENA_DICT_STR_INDEX_CACHE_MAX_MB",
        )?,
        page_cache_max_mb: resolve_opt_env_usize(
            inputs.page_cache_max_mb,
            "RENA_PAGE_CACHE_MAX_MB",
        )?,
        ifa_cache_max_mb: resolve_opt_env_usize(inputs.ifa_cache_max_mb, "RENA_IFA_CACHE_MAX_MB")?,
        rdf12_cache_max_mb: resolve_opt_env_usize(
            inputs.rdf12_cache_max_mb,
            "RENA_RDF12_CACHE_MAX_MB",
        )?,
        cold_freeze_threshold: resolve_opt_env_usize(
            inputs.cold_freeze_threshold,
            "RENA_COLD_FREEZE_THRESHOLD",
        )?,
        dict_freeze_threshold: resolve_opt_env_usize(
            inputs.dict_freeze_threshold,
            "RENA_DICT_FREEZE_THRESHOLD",
        )?,
        rdf12_freeze_threshold: resolve_opt_env_usize(
            inputs.rdf12_freeze_threshold,
            "RENA_RDF12_FREEZE_THRESHOLD",
        )?,
        dict_logged_max_entries: None,
        wal_checkpoint_mb: resolve_opt_env_usize(
            inputs.wal_checkpoint_mb,
            "RENA_WAL_CHECKPOINT_MB",
        )?,
        checkpoint_max_parallel_writers: None,
    })?;
    Ok(MemoryGovernanceOptions {
        storage_ifa: resolve_env_on_off(inputs.storage_ifa, "RENA_STORAGE_IFA", false)?,
        storage_cold_tier: resolve_env_on_off(
            inputs.storage_cold_tier,
            "RENA_STORAGE_COLD_TIER",
            true,
        )?,
        cold_read_mode: resolve_env_cold_read_mode(
            inputs.cold_read_mode,
            "RENA_COLD_READ_MODE",
            rena_storage::ColdReadMode::Auto,
        )?,
        verify_on_open: resolve_env_verify_on_open(
            inputs.verify_on_open,
            "RENA_STORAGE_VERIFY_ON_OPEN",
            rena_storage::VerifyOnOpenMode::Fast,
        )?,
        plan,
    })
}

/// M-3：memory/disk 两分支尾部重复段抽出——bind+serve（M-2：bind 晚至装配完成后）
/// 批 I T2：union_default_graphs 开关集透传 build_router_with_options（ADR-I1）
/// 批 AI（ADR-AI2/AI3）：acl 透传 + TLS 分支（axum-server no-provider + ring）
/// 批 AL（ADR-AL1）：rate 透传 + into_make_service_with_connect_info
///（IP 层限流键需 RemoteAddr——connect info 恒接，非限流态零行为差）
/// 批 AO（ADR-AO1）：action 挂载透传 build_router_full_with_actions
///（action = None 时与 build_router_full_with_gates 行为逐字一致）
/// 批 AP（ADR-AP2）：oag_tools 挂载透传 build_router_full_with_oag_tools
///（oag_tools = None 时与 build_router_full_with_actions 行为逐字一致）
/// 批 AR（ADR-AR3）：neurosym 挂载透传 build_router_full_with_neurosym
///（neurosym = None 时与 build_router_full_with_oag_tools 行为逐字一致）
/// 批 BX2（ADR-BX2-6-6）：mcp_allowed_hosts 透传 with_mcp_allowed_hosts
///（空 Vec = SDK loopback-only 缺省零破坏）
#[allow(clippy::too_many_arguments)]
async fn serve_with_admin<D>(
    datasets: HashMap<String, D>,
    default_dataset: String,
    default_db_type: Option<String>,
    port: u16,
    desc: String,
    load_roots: Vec<PathBuf>,
    union_default_graphs: HashSet<String>,
    dataset_factory: Option<rena_fuseki::state::DatasetFactory<D>>,
    dynamic_union_default: bool,
    auth: Option<std::sync::Arc<dyn rena_fuseki::auth::AuthPolicy>>,
    max_datasets: Option<usize>,
    acl: Option<std::sync::Arc<dyn rena_fuseki::auth::AclPolicy>>,
    rate_limit: Option<std::sync::Arc<dyn rena_fuseki::rate_limit::RateLimitPolicy>>,
    tls: Option<(String, String)>,
    action: Option<std::sync::Arc<rena_fuseki::action_http::ActionMount>>,
    oag_tools: Option<std::sync::Arc<rena_fuseki::oag_tools_http::OagToolsMount>>,
    neurosym: Option<std::sync::Arc<rena_fuseki::neurosym_http::NeurosymMount>>,
    reasoner: Option<rena_fuseki::state::ReasonerConfig>,
    slow_query_ms: u64,
    max_query_ms: u64,
    max_query_records: u64,
    max_query_memory_mb: u64,
    gsp_max_body_mb: u64,
    cluster: Option<std::sync::Arc<dyn rena_fuseki::cluster_http::ClusterMessageSink>>,
    backup_dir: Option<String>,
    agent_perms: Option<std::sync::Arc<rena_oag::permission::AgentPermissions>>,
    mcp_allowed_hosts: Vec<String>,
    // 批 BY（ADR-BY4）：Kafka 流 spec 列表（形态校验/连接装配在本函数——
    // M-2 纪律：全部解析完成后才 bind 端口，非法 spec 启动期暴露）
    stream_kafka: Vec<String>,
    vector_field: Vec<String>,
    service_allowed_host: Vec<String>,
    ui_public_origin: Option<String>,
    apiserver_options: apiserver_wiring::ApiServerWiringOptions,
    hnsw_cache_max_entries: usize,
    hnsw_cache_max_mb: usize,
    memory_governance: MemoryGovernanceOptions,
) -> Result<(), Box<dyn Error>>
where
    D: Dataset + Send + Sync + 'static,
    D::G: Send + Sync,
{
    // 批 BI（日志规范 L1，RENA-ARCH-002）：启动配置摘要 INFO——进程「实际
    // 以什么配置在跑」的唯一快照（排障第一入口：拿一条日志即知装配全貌，
    // 无需回查启动命令行）。bool 面只记开关不记内容（凭证/路径细节不落）
    {
        let mut ds_names: Vec<&String> = datasets.keys().collect();
        ds_names.sort();
        let mut union_names: Vec<&String> = union_default_graphs.iter().collect();
        union_names.sort();
        tracing::info!(
            allocator = ACTIVE_ALLOCATOR,
            desc = %desc,
            port,
            datasets = ?ds_names,
            auth_enabled = auth.is_some(),
            acl_enabled = acl.is_some(),
            rate_limit_enabled = rate_limit.is_some(),
            max_datasets = ?max_datasets,
            tls_enabled = tls.is_some(),
            actions_mounted = action.is_some(),
            oag_tools_mounted = oag_tools.is_some(),
            providers_mounted = neurosym.is_some(),
            reasoning = ?reasoner,
            union_default_graphs = ?union_names,
            slow_query_ms,
            max_query_ms,
            max_query_records,
            max_query_memory_mb,
            gsp_max_body_mb,
            backup_dir_enabled = backup_dir.is_some(),
            agent_perms_enabled = agent_perms.is_some(),
            mcp_allowed_hosts = ?mcp_allowed_hosts,
            memory_budget_mb = memory_governance.plan.budget_mb,
            dict_cache_max_mb = memory_governance.plan.dict_cache_max_mb,
            page_cache_max_mb = memory_governance.plan.page_cache_max_mb,
            ifa_cache_max_mb = memory_governance.plan.ifa_cache_max_mb,
            rdf12_cache_max_mb = memory_governance.plan.rdf12_cache_max_mb,
            wal_checkpoint_mb = memory_governance.plan.wal_checkpoint_mb,
            storage_ifa = if memory_governance.storage_ifa { "on" } else { "off" },
            aux_cache_max_mb = memory_governance.plan.aux_cache_max_mb,
            global_query_memory_mb = memory_governance.plan.global_query_memory_mb,
            "rena serve 启动配置摘要"
        );
    }
    // 批 I T2 评审修复 M-2：装配期对账——开关集 ⊄ 已注册数据集名集时打
    // warning（列出未匹配名，拼错位/空串场景由此暴露）。不 fail-fast：
    // 薄壳只透传不裁决（SSOT 在 AppState，未匹配名 silently ignore 的
    // 行为由 union_default_http.rs::union_http_unknown_switch_names_ignored 锁定）
    let mut unmatched: Vec<&String> = union_default_graphs
        .iter()
        .filter(|name| !datasets.contains_key(*name))
        .collect();
    if !unmatched.is_empty() {
        unmatched.sort();
        let mut registered: Vec<&String> = datasets.keys().collect();
        registered.sort();
        tracing::warn!(
            "unionDefaultGraph 开关集含未注册数据集名（将被忽略）：{:?}；已注册数据集：{:?}",
            unmatched,
            registered
        );
    }
    // 批 AA（ADR-AA2）：工厂 + 动态建库 union 缺省透传 admin 装配入口；
    // 批 AI（ADR-AI2）：ACL 经 build_router_full_with_acl（acl=None 时与
    // build_router_full 行为逐字一致）；批 AL（ADR-AL1）：三门全参装配
    //（rate=None 时与 build_router_full_with_acl 行为逐字一致）；
    // 批 AO（ADR-AO1）：action 挂载（action=None 时与 build_router_full_with_gates
    // 行为逐字一致）；批 AP（ADR-AP2）：OAG tools 挂载
    //（oag_tools=None 时与 build_router_full_with_actions 行为逐字一致）；
    // 批 AR（ADR-AR3）：neurosym 挂载（neurosym=None 时与
    // build_router_full_with_oag_tools 行为逐字一致）
    // 批 BJ（ADR-BJ5，工单 R4）： AppState 直构（镜像 build_router_full_with_reasoning
    // 终端装配链）——保留 datasets Arc 句柄给周期 checkpoint 任务与优雅关停
    // 收尾（Router 消费 state 后无取回面）
    let reg_datasets: HashMap<String, Arc<D>> = datasets
        .into_iter()
        .map(|(name, ds)| (name, Arc::new(ds)))
        .collect();
    let registry = Arc::new(rena_storage::DatasetRegistry::with_options(
        reg_datasets,
        union_default_graphs,
        default_dataset,
        default_db_type,
    ));
    if let Some(factory) = dataset_factory {
        let reg_factory: rena_storage::RegistryDatasetFactory<D> =
            Arc::new(move |db_type, name| factory(db_type, name).map(Arc::new));
        registry.set_factory(Some(reg_factory));
    }
    registry.set_dynamic_union_default(dynamic_union_default);
    registry.set_max_datasets(max_datasets);
    registry.set_backup_dir(backup_dir.as_ref().map(std::path::PathBuf::from));

    let load_roots_norm: Vec<PathBuf> = load_roots
        .into_iter()
        .filter_map(rena_fuseki::normalize_root)
        .collect();
    let st = rena_fuseki::state::AppState::from_registry(
        Arc::clone(&registry),
        load_roots_norm,
        auth.clone(),
    )
    .with_max_datasets(max_datasets)
    .with_acl(acl.clone())
    .with_rate_limit(rate_limit)
    .with_actions(action)
    .with_oag_tools(oag_tools)
    .with_neurosym(neurosym.clone())
    .with_reasoner(reasoner)
    .with_slow_query_ms(slow_query_ms)
    .with_query_limits(max_query_ms, max_query_records)
    .with_query_memory_limit(max_query_memory_mb)
    .with_vector_fields(parse_vector_fields(&vector_field))
    // 批 CE（P3 #4）：SERVICE 联邦执行器恒装配——白名单空 = loopback
    // only（ServiceAllowedHosts 默认面；联邦回环/本地双实例开箱即用，
    // 跨主机须显式 --service-allowed-host；SSRF 守卫 fail-closed 在
    // executor 内部）
    .with_service_executor(Some(std::sync::Arc::new(
        rena_fuseki::service_http::HttpServiceExecutor::new(
            rena_fuseki::service_http::ServiceAllowedHosts(service_allowed_host.clone()),
        ),
    )))
    .with_gsp_body_limit(match gsp_max_body_mb {
        0 => None,
        mb => Some((mb as usize).saturating_mul(1024 * 1024)),
    })
    .with_backup_dir(backup_dir.map(std::path::PathBuf::from))
    .with_agent_perms(agent_perms)
    // 批 BX2（ADR-BX2-6-6）：MCP Host 校验白名单透传（空 Vec = SDK
    // loopback-only 缺省零破坏）
    .with_mcp_allowed_hosts(mcp_allowed_hosts)
    .with_cluster(cluster)
    .with_hnsw_cache_limits(
        hnsw_cache_max_entries.max(1),
        hnsw_cache_max_mb.max(1).saturating_mul(1024 * 1024),
    )
    .with_aux_cache_limits(
        memory_governance
            .plan
            .aux_cache_max_mb
            .saturating_mul(1024 * 1024),
        rena_fuseki::DEFAULT_AUX_CACHE_MAX_ENTRIES_PER_TABLE,
    )
    .with_global_query_memory_mb(memory_governance.plan.global_query_memory_mb as u64);

    let built_apiserver = apiserver_wiring::build_apiserver_router(
        &apiserver_options,
        Arc::clone(&registry),
        auth,
        acl,
        Some(st.clone()),
    )?;
    tracing::info!(
        plugins = built_apiserver.plugin_count,
        api_groups = built_apiserver.api_group_count,
        mcp_tools = built_apiserver.mcp_tool_count,
        compat_fuseki = built_apiserver.compat_fuseki_mounted,
        "rena-apiserver 统一网关装配完成"
    );
    let datasets_handle = registry.datasets_arc();
    // 批 BY（ADR-BY4/BY5/BY9）：Kafka 流摄入装配——spec 全部解析 +
    // broker 首连完成后才进 serve 分支（M-2 纪律：配置错误启动期暴露，
    // 不先占端口）。每流名一个 spawn_blocking 任务（run_batch 同步型，
    // poll 内 max_wait 500ms，不占 tokio runtime worker）；优雅关停后置
    // stop 位 + join 收敛（尾批游标已同事务落盘，断点即恢复点）
    #[cfg_attr(not(feature = "kafka"), allow(unused_mut))] // push 点在 cfg(kafka) 臂
    let mut stream_handles: Vec<tokio::task::JoinHandle<()>> = Vec::new();
    let stream_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if !stream_kafka.is_empty() {
        // ADR-BY9（v1 绑定裁决）：流绑定主 dataset——serve 单库形态
        //（注册表恰一条目）。静态多库/动态建库后形态一律启动 fail-fast
        // 精确文案；按流绑定 ?dataset= 扩展归 v1.1（台账登记）
        let registered = datasets_handle.read().map(|m| m.len()).unwrap_or(0);
        if registered != 1 {
            return Err(format!(
                "--stream-kafka v1 绑定主 dataset（要求注册数据集恰 1 个，实际 {registered} 个）——按流绑定 ?dataset= 扩展归 v1.1（ADR-BY9）"
            )
            .into());
        }
        // spec 全量解析先行（fail-fast：任一非法即拒，与 feature 开关无关——
        // 无 kafka feature 构建同样给得出形态级错误文案）
        let mut cfgs: Vec<rena_server::KafkaStreamConfig> = Vec::with_capacity(stream_kafka.len());
        for spec in &stream_kafka {
            cfgs.push(
                rena_server::parse_stream_spec(spec)
                    .map_err(|e| format!("--stream-kafka spec 非法（{spec:?}）：{e}"))?,
            );
        }
        #[cfg(not(feature = "kafka"))]
        return Err(format!(
            "--stream-kafka 需要 kafka feature 构建（cargo build --features kafka）——{} 条 spec 已解析合法，但本构建未启用 kafka feature（ADR-BY4 依赖纪律：rskafka 拉 C 构建链不进默认构建）",
            cfgs.len()
        )
        .into());
        #[cfg(feature = "kafka")]
        for cfg in cfgs {
            let bound_ds = datasets_handle
                .read()
                .ok()
                .and_then(|m| m.keys().next().cloned())
                .ok_or("数据集注册表读取失败（RwLock poisoned）")?;
            let source = rena_server::KafkaStreamSource::connect(cfg.clone())
                .await
                .map_err(|e| {
                    format!(
                        "--stream-kafka broker 首连失败（name={} brokers={:?}）：{e}",
                        cfg.name, cfg.brokers
                    )
                })?;
            let cursor_label = format!("{}:{}", cfg.topic, cfg.partition);
            let mut ing =
                rena_storage::stream::StreamIngestor::<D>::new(&cfg.name, Box::new(source))
                    .map_err(|e| format!("--stream-kafka ingestor 装配失败：{e}"))?
                    .with_format(cfg.format.to_engine())
                    .with_batch_size(cfg.batch)
                    .with_from(cfg.from.to_engine());
            // ADR-BY6 + 批 CC：hook 内只 prepare；run_batch 成功返回即事务已
            // commit，再由流循环 publish。候选槽失败批会被清空，绝不发布未提交态。
            let prepared_reasoning = std::sync::Arc::new(std::sync::Mutex::new(None));
            if reasoner.is_some() {
                let st2 = st.clone();
                let dsn = bound_ds.clone();
                let prepared2 = prepared_reasoning.clone();
                ing = ing.with_reasoning_hook(Box::new(move |ds: &D, tx, del, ins| {
                    let prepared =
                        rena_fuseki::prepare_reasoning_write(&st2, &dsn, ds, tx, del, ins)?;
                    *prepared2
                        .lock()
                        .map_err(|_| "prepared reasoning state lock poisoned".to_string())? =
                        prepared;
                    Ok(())
                }));
            }
            let stop2 = stream_stop.clone();
            let dh = datasets_handle.clone();
            let stream_state = st.clone();
            let sname = cfg.name.clone();
            tracing::info!(
                stream = %sname,
                brokers = ?cfg.brokers,
                topic = %cfg.topic,
                partition = cfg.partition,
                ds = %bound_ds,
                batch = cfg.batch,
                "流摄入任务启动"
            );
            stream_handles.push(tokio::task::spawn_blocking(move || {
                let mut backoff = std::time::Duration::from_millis(50);
                while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
                    let tick = std::time::Instant::now();
                    let dataset = match dh.read() {
                        Ok(guard) => guard.get(&bound_ds).cloned(),
                        Err(_) => {
                            tracing::warn!(stream = %sname, "数据集注册表锁中毒——流任务退出");
                            break;
                        }
                    };
                    let res = dataset.map(|dataset| {
                        let reasoning_lock = if reasoner.is_some() {
                            Some(stream_state.reasoner_write_lock(&bound_ds))
                        } else {
                            None
                        }
                        .transpose()?;
                        let _reasoning_guard = reasoning_lock
                            .as_ref()
                            .map(|lock| {
                                lock.lock()
                                    .map_err(|_| "reasoner write lock poisoned".to_string())
                            })
                            .transpose()?;
                        if let Ok(mut slot) = prepared_reasoning.lock() {
                            *slot = None;
                        }
                        let stats = ing.run_batch(dataset.as_ref())?;
                        let prepared = prepared_reasoning
                            .lock()
                            .map_err(|_| "prepared reasoning state lock poisoned".to_string())?
                            .take();
                        rena_fuseki::commit_reasoning_state(
                            &stream_state,
                            &bound_ds,
                            dataset.as_ref(),
                            prepared,
                        )?;
                        Ok::<_, String>(stats)
                    });
                    match res {
                        Some(Ok(stats)) => {
                            if stats.polled == 0 {
                                // 空批零写短路——指数退避 50ms→1s 封顶
                                backoff = (backoff * 2).min(std::time::Duration::from_secs(1));
                            } else {
                                backoff = std::time::Duration::from_millis(50);
                                rena_fuseki::observability::record_stream_batch(
                                    &sname,
                                    &cursor_label,
                                    &stats,
                                    tick.elapsed(),
                                );
                                tracing::debug!(
                                    stream = %sname,
                                    polled = stats.polled,
                                    parsed = stats.parsed,
                                    committed = stats.committed,
                                    deadlettered = stats.deadlettered,
                                    cursor = stats.cursor_after,
                                    "流批提交"
                                );
                                if stats.deadlettered > 0 {
                                    tracing::warn!(
                                        stream = %sname,
                                        deadlettered = stats.deadlettered,
                                        cursor = stats.cursor_after,
                                        "流批含死信行（已入死信图，主图未污染）"
                                    );
                                }
                            }
                        }
                        Some(Err(e)) => {
                            tracing::warn!(
                                stream = %sname,
                                error = %e,
                                "流批失败——整批回滚，游标未推进（下一批重拉重放安全）"
                            );
                            backoff = std::time::Duration::from_secs(1);
                        }
                        None => {
                            tracing::warn!(stream = %sname, "绑定 dataset 已摘除——流任务退出");
                            break;
                        }
                    }
                    std::thread::sleep(backoff);
                }
                tracing::info!(stream = %sname, "流摄入任务退出（优雅关停）");
            }));
        }
    }
    let app = if built_apiserver.compat_fuseki_mounted {
        let st = st.with_rls_port(built_apiserver.lo_rls_port.clone());
        let fuseki_router = rena_fuseki::ui_security::configure_transport(
            rena_fuseki::routes::router(st),
            tls.is_some(),
            ui_public_origin.as_deref(),
        )?;
        built_apiserver.router.merge(fuseki_router)
    } else {
        built_apiserver.router
    };
    // 批 BJ（ADR-BJ5，工单 R4）：周期 checkpoint（60s）——改为阈值门控 `maybe_checkpoint()`
    //（`WAL_CHECKPOINT_TX_THRESHOLD` / `--wal-checkpoint-mb` / `dirty_pressure`），避免大库写满
    // 期间每 60s 无条件重写全量基线导致 `O(N^2)` 写放大，并经 `spawn_blocking` 避免阻塞 Tokio worker
    {
        let ck = datasets_handle.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(std::time::Duration::from_secs(60));
            iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            iv.tick().await; // 首拍立即——跳过（启动期无脏数据）
            loop {
                iv.tick().await;
                let datasets: Vec<(String, Arc<D>)> = ck
                    .read()
                    .map(|registry| {
                        registry
                            .iter()
                            .map(|(name, dataset)| (name.clone(), Arc::clone(dataset)))
                            .collect()
                    })
                    .unwrap_or_default();
                let _ = tokio::task::spawn_blocking(move || {
                    for (name, dataset) in datasets {
                        if let Err(e) = dataset.maybe_checkpoint() {
                            tracing::warn!(ds = %name, error = %e, "周期 checkpoint 失败");
                        }
                    }
                })
                .await;
            }
        });
    }
    let gc_interval = apiserver_options.gc_interval_secs;
    if gc_interval > 0 {
        let admin_for_gc = Arc::clone(&built_apiserver.dataset_admin);
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(std::time::Duration::from_secs(gc_interval));
            iv.tick().await;
            loop {
                iv.tick().await;
                let now_ts = current_utc_rfc3339();
                let admin_snap = Arc::clone(&admin_for_gc);
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(records) = admin_snap.list() {
                        for rec in records {
                            let _ = admin_snap.run_gc(
                                &rec.name,
                                rena_plugin_spi::DatasetGcRequest {
                                    branch: None,
                                    anchored_at: Some(now_ts.clone()),
                                    dry_run: false,
                                    purge_expired: true,
                                    purge_rejected: false,
                                },
                            );
                        }
                    }
                })
                .await;
            }
        });
    }
    if let Some(lo_sweeper) = built_apiserver.lo_gc_sweeper.clone() {
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(std::time::Duration::from_secs(30));
            iv.tick().await;
            loop {
                iv.tick().await;
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let sweeper = std::sync::Arc::clone(&lo_sweeper);
                let _ = tokio::task::spawn_blocking(move || sweeper(now_ms)).await;
            }
        });
    }
    // 批 AL（ADR-AL1）：connect info 恒接——IP 层限流键需 RemoteAddr
    //（axum ConnectInfo 扩展；非限流态仅多注入一个扩展，零行为差）。
    // axum-server 的 Transport 实现 Connected<SocketAddr>（remote addr），
    // TLS 分支同面
    let make = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    // 批 AI（ADR-AI3）：TLS 分支——axum-server（tls-rustls-no-provider）+
    // rustls ring provider（aws-lc-rs C 构建链禁入：metrics-exporter-
    // prometheus default-features=false 先例同源纪律）。provider 进程级
    // 安装一次（已装则忽略——幂等）；证书/私钥装载失败 = 启动期致命错
    //（M-2：bind 前暴露，不先占端口）。axum_server::bind_rustls 内部
    // bind → 此处不再经 tokio TcpListener
    if let Some((cert, key)) = tls {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(&cert, &key)
            .await
            .map_err(|e| format!("TLS 证书/私钥装载失败（cert={cert:?}, key={key:?}）：{e}"))?;
        // 批 BI（日志规范 L2）：监听行结构化（消息文本保持既有形态——
        // 脚本/肉眼依赖的 "rena listening on ..." 子串不变）
        tracing::info!(port, tls = true, desc = %desc, "rena listening on https://0.0.0.0:{port} ({desc})");
        let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
        let handle = axum_server::Handle::new();
        let stop_handle = handle.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            stop_handle.graceful_shutdown(Some(std::time::Duration::from_secs(15)));
        });
        let acceptor = axum_server::tls_rustls::RustlsAcceptor::new(config)
            .acceptor(axum_server::accept::NoDelayAcceptor::new());
        axum_server::bind(addr)
            .acceptor(acceptor)
            .handle(handle)
            .serve(make)
            .await?;
        stop_streams(&stream_stop, stream_handles).await;
        final_checkpoint(&datasets_handle);
        return Ok(());
    }
    use axum::serve::ListenerExt as _;
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!(port, tls = false, desc = %desc, "rena listening on 0.0.0.0:{port} ({desc})");
    // 批 BJ（ADR-BJ5，工单 R4）：优雅关停——SIGTERM/Ctrl-C 触发后等待在飞
    // 请求收尾（docker stop 10s 宽限内），退出前全体 dataset 收尾 checkpoint
    //（重启即页加载直读，WAL 增量近零——「重启到可服务」窗口最小化）；
    // 宽限超限被 SIGKILL 的残余由 60s 周期 checkpoint 兜底
    let listener = listener.tap_io(|tcp_stream| {
        if let Err(err) = tcp_stream.set_nodelay(true) {
            tracing::trace!(error = %err, "failed to set TCP_NODELAY on HTTP connection");
        }
    });
    axum::serve(listener, make)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    stop_streams(&stream_stop, stream_handles).await;
    final_checkpoint(&datasets_handle);
    Ok(())
}

/// 批 BY（ADR-BY4）：流任务优雅收敛——置 stop 位后逐任务 join（单任务
/// 3s 上限兜底：poll max_wait 500ms + backoff ≤1s，正常一拍内退出；
/// 超时不阻断进程退出——游标/数据同事务已落，断点即恢复点）
async fn stop_streams(
    stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    handles: Vec<tokio::task::JoinHandle<()>>,
) {
    if handles.is_empty() {
        return;
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for h in handles {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), h).await;
    }
}

fn current_utc_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

fn load_stats(file: &str, dataset: &str) -> Result<(), Box<dyn Error>> {
    let quads = parse_rdf_file(file)?;
    let n = quads.len();
    println!("{{\"dataset\": \"{dataset}\", \"quads\": {n}}}");
    Ok(())
}

/// 批 BV（ADR-BV3/BV4）：restore 命令——RNBK 封套 → 标准单机 dataset 目录
/// （快照安装 + 增量段转写为 wal.log，DiskDataset::open 既有回放补齐到 T）。
/// 薄壳：只解析参数/打印，全部逻辑委托 rena-storage backup 模块。
fn restore_cmd(backup: &str, dir: &str, txid: Option<u64>) -> Result<(), Box<dyn Error>> {
    let info = rena_storage::backup::restore_from_file(
        std::path::Path::new(backup),
        std::path::Path::new(dir),
        txid,
    )?;
    println!(
        "{{\"backup\": \"{backup}\", \"dir\": \"{dir}\", \"restoredTxid\": {}, \"snapshotBytes\": {}, \"incrementalBytes\": {}}}",
        info.max_txid, info.snap_len, info.incr_len
    );
    println!("恢复完成（PITR 点 = txid {}）——产物为标准单机 dataset 目录，可直接：rena serve --storage disk --dir {dir}", info.max_txid);
    Ok(())
}

/// 批 BJ（ADR-BJ5，工单 R4）：关停收尾 checkpoint——全体 dataset 落盘 +
/// WAL 截断（失败仅告警不阻断退出——周期 checkpoint 已兜底）
fn final_checkpoint<D>(datasets: &Arc<std::sync::RwLock<HashMap<String, Arc<D>>>>)
where
    D: rena_storage::Dataset,
{
    let snapshot: Vec<(String, Arc<D>)> = datasets
        .read()
        .map(|registry| {
            registry
                .iter()
                .map(|(name, dataset)| (name.clone(), Arc::clone(dataset)))
                .collect()
        })
        .unwrap_or_default();
    for (name, dataset) in snapshot {
        if let Err(e) = dataset.checkpoint_hint() {
            tracing::warn!(ds = %name, error = %e, "关停收尾 checkpoint 失败");
        }
    }
}

/// 批 BJ（ADR-BJ5，工单 R4）：关停信号——Ctrl-C / Unix SIGTERM 任一触发
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn cli_and_env_cold_tier_options_parse_and_precedence() {
        let _g = ENV_LOCK.lock().unwrap();
        let vars = [
            "RENA_MEMORY_BUDGET_MB",
            "RENA_STORAGE_COLD_TIER",
            "RENA_COLD_READ_MODE",
            "RENA_STORAGE_VERIFY_ON_OPEN",
            "RENA_COLD_FREEZE_THRESHOLD",
            "RENA_COLD_CACHE_MAX_MB",
            "RENA_DICT_CACHE_MAX_MB",
            "RENA_DICT_FORWARD_CACHE_MAX_MB",
            "RENA_DICT_STR_INDEX_CACHE_MAX_MB",
            "RENA_DICT_FREEZE_THRESHOLD",
            "RENA_IFA_CACHE_MAX_MB",
            "RENA_RDF12_CACHE_MAX_MB",
            "RENA_RDF12_FREEZE_THRESHOLD",
            "RENA_WAL_CHECKPOINT_MB",
            "RENA_AUX_CACHE_MAX_MB",
            "RENA_GLOBAL_QUERY_MEMORY_MB",
        ];
        for v in vars {
            std::env::remove_var(v);
        }

        let gov_from_cmd = |cmd: Cmd| -> Result<MemoryGovernanceOptions, Box<dyn Error>> {
            let Cmd::Serve {
                memory_budget_mb,
                dict_cache_max_mb,
                page_cache_max_mb,
                storage_ifa,
                storage_cold_tier,
                cold_read_mode,
                verify_on_open,
                cold_freeze_threshold,
                cold_cache_max_mb,
                dict_forward_cache_max_mb,
                dict_str_index_cache_max_mb,
                dict_freeze_threshold,
                ifa_cache_max_mb,
                rdf12_cache_max_mb,
                rdf12_freeze_threshold,
                wal_checkpoint_mb,
                aux_cache_max_mb,
                global_query_memory_mb,
                ..
            } = cmd
            else {
                panic!("expected Serve")
            };
            resolve_memory_governance(CliMemoryInputs {
                memory_budget_mb,
                dict_cache_max_mb,
                page_cache_max_mb,
                storage_ifa,
                storage_cold_tier,
                cold_read_mode,
                verify_on_open,
                cold_freeze_threshold,
                cold_cache_max_mb,
                dict_forward_cache_max_mb,
                dict_str_index_cache_max_mb,
                dict_freeze_threshold,
                ifa_cache_max_mb,
                rdf12_cache_max_mb,
                rdf12_freeze_threshold,
                wal_checkpoint_mb,
                aux_cache_max_mb,
                global_query_memory_mb,
            })
        };

        // 1. Default values (budget = 0 legacy)
        let cli_def = Cli::try_parse_from(["rena", "serve"]).unwrap();
        let gov_def = gov_from_cmd(cli_def.cmd).unwrap();
        let opts_def = gov_def.disk_options();
        assert_eq!(gov_def.plan.budget_mb, 0);
        assert!(opts_def.cold_tier_enabled);
        assert_eq!(opts_def.cold_read_mode, rena_storage::ColdReadMode::Auto);
        assert_eq!(opts_def.cold_freeze_threshold, 250_000);
        assert_eq!(opts_def.cold_cache_max_bytes, 32 * 1024 * 1024);
        assert_eq!(
            opts_def.dict_forward_cache_max_bytes,
            rena_storage::DEFAULT_DICT_FORWARD_CACHE_MAX_BYTES
        );
        assert_eq!(
            opts_def.dict_str_index_cache_max_bytes,
            rena_storage::DEFAULT_DICT_STR_INDEX_CACHE_MAX_BYTES
        );
        assert_eq!(
            opts_def.dict_freeze_threshold,
            rena_storage::DEFAULT_DICT_FREEZE_THRESHOLD
        );
        assert_eq!(
            opts_def,
            rena_storage::DiskOptions {
                enable_ifa: false,
                ..Default::default()
            }
        );

        // 2. Environment fallback + invalid rejection
        std::env::set_var("RENA_STORAGE_COLD_TIER", "off");
        std::env::set_var("RENA_COLD_READ_MODE", "in-memory");
        std::env::set_var("RENA_COLD_FREEZE_THRESHOLD", "12345");
        std::env::set_var("RENA_COLD_CACHE_MAX_MB", "16");
        std::env::set_var("RENA_DICT_FORWARD_CACHE_MAX_MB", "24");
        std::env::set_var("RENA_DICT_STR_INDEX_CACHE_MAX_MB", "12");
        std::env::set_var("RENA_DICT_FREEZE_THRESHOLD", "54321");
        std::env::set_var("RENA_WAL_CHECKPOINT_MB", "768");
        std::env::set_var("RENA_IFA_CACHE_MAX_MB", "6");
        std::env::set_var("RENA_RDF12_CACHE_MAX_MB", "7");
        std::env::set_var("RENA_RDF12_FREEZE_THRESHOLD", "33333");
        let cli_env = Cli::try_parse_from(["rena", "serve"]).unwrap();
        let opts_env = gov_from_cmd(cli_env.cmd).unwrap().disk_options();
        assert!(!opts_env.cold_tier_enabled);
        assert_eq!(
            opts_env.cold_read_mode,
            rena_storage::ColdReadMode::InMemory
        );
        assert_eq!(opts_env.cold_freeze_threshold, 12_345);
        assert_eq!(opts_env.cold_cache_max_bytes, 16 * 1024 * 1024);
        assert_eq!(opts_env.dict_forward_cache_max_bytes, 24 * 1024 * 1024);
        assert_eq!(opts_env.dict_str_index_cache_max_bytes, 12 * 1024 * 1024);
        assert_eq!(opts_env.dict_freeze_threshold, 54_321);
        assert_eq!(opts_env.wal_checkpoint_bytes, 768 * 1024 * 1024);
        assert_eq!(opts_env.ifa_cache_max_bytes, 6 * 1024 * 1024);
        assert_eq!(opts_env.rdf12_cache_max_bytes, 7 * 1024 * 1024);
        assert_eq!(opts_env.rdf12_freeze_threshold, 33_333);

        // 3. Explicit CLI flags override env vars, and budget derivation follows CLI > Env > Budget > Default
        std::env::remove_var("RENA_DICT_FREEZE_THRESHOLD");
        std::env::remove_var("RENA_WAL_CHECKPOINT_MB");
        std::env::set_var("RENA_MEMORY_BUDGET_MB", "512");
        let cli_ovr = Cli::try_parse_from([
            "rena",
            "serve",
            "--memory-budget-mb",
            "1280",
            "--storage-cold-tier",
            "on",
            "--cold-read-mode",
            "paged",
            "--cold-freeze-threshold",
            "0",
            "--cold-cache-max-mb",
            "8",
            "--dict-forward-cache-max-mb",
            "4",
            "--dict-str-index-cache-max-mb",
            "2",
            "--dict-freeze-threshold",
            "0",
            "--wal-checkpoint-mb",
            "900",
        ])
        .unwrap();
        let gov_ovr = gov_from_cmd(cli_ovr.cmd).unwrap();
        let opts_ovr = gov_ovr.disk_options();
        assert_eq!(gov_ovr.plan.budget_mb, 1280);
        assert!(opts_ovr.cold_tier_enabled);
        assert_eq!(opts_ovr.cold_read_mode, rena_storage::ColdReadMode::Paged);
        assert_eq!(opts_ovr.cold_freeze_threshold, 0);
        assert_eq!(opts_ovr.cold_cache_max_bytes, 8 * 1024 * 1024);
        assert_eq!(opts_ovr.dict_forward_cache_max_bytes, 4 * 1024 * 1024);
        assert_eq!(opts_ovr.dict_str_index_cache_max_bytes, 2 * 1024 * 1024);
        assert_eq!(opts_ovr.dict_freeze_threshold, 0);
        assert_eq!(opts_ovr.wal_checkpoint_bytes, 900 * 1024 * 1024);
        // Env RENA_IFA_CACHE_MAX_MB=6 overrides budget-derived (3% of 1024 = 30), while dict_cache (unoverridden) comes from budget!
        assert_eq!(opts_ovr.ifa_cache_max_bytes, 6 * 1024 * 1024);
        assert_eq!(gov_ovr.plan.dict_cache_max_mb, 1024 * 15 / 100);
        assert_eq!(opts_ovr.checkpoint_max_parallel_writers, 2);

        // 4. Budget < 64 && != 0 fail-fast (CLI & env), budget=0 explicit restores legacy
        assert!(resolve_memory_governance(CliMemoryInputs {
            memory_budget_mb: Some(63),
            ..Default::default()
        })
        .is_err());
        std::env::set_var("RENA_MEMORY_BUDGET_MB", "32");
        assert!(resolve_memory_governance(CliMemoryInputs::default()).is_err());
        std::env::set_var("RENA_MEMORY_BUDGET_MB", "0");
        assert_eq!(
            resolve_memory_governance(CliMemoryInputs::default())
                .unwrap()
                .plan
                .global_query_memory_mb,
            rena_storage::DEFAULT_GLOBAL_QUERY_MEMORY_MB
        );

        // 5. Invalid CLI / env values rejected fail-fast
        assert!(Cli::try_parse_from(["rena", "serve", "--cold-read-mode", "bogus"]).is_err());
        std::env::set_var("RENA_COLD_READ_MODE", "bogus");
        assert!(resolve_memory_governance(CliMemoryInputs::default()).is_err());
        std::env::remove_var("RENA_COLD_READ_MODE");

        // 6. --storage-verify-on-open / RENA_STORAGE_VERIFY_ON_OPEN
        let default_gov = resolve_memory_governance(CliMemoryInputs::default()).unwrap();
        assert_eq!(
            default_gov.verify_on_open,
            rena_storage::VerifyOnOpenMode::Fast
        );
        std::env::set_var("RENA_STORAGE_VERIFY_ON_OPEN", "full");
        let env_gov = resolve_memory_governance(CliMemoryInputs::default()).unwrap();
        assert_eq!(env_gov.verify_on_open, rena_storage::VerifyOnOpenMode::Full);
        let cli =
            Cli::try_parse_from(["rena", "serve", "--storage-verify-on-open", "fast"]).unwrap();
        let cli_gov = gov_from_cmd(cli.cmd).unwrap();
        assert_eq!(cli_gov.verify_on_open, rena_storage::VerifyOnOpenMode::Fast);
        assert!(
            Cli::try_parse_from(["rena", "serve", "--storage-verify-on-open", "bogus"]).is_err()
        );
        std::env::set_var("RENA_STORAGE_VERIFY_ON_OPEN", "bogus");
        assert!(resolve_memory_governance(CliMemoryInputs::default()).is_err());

        for v in vars {
            std::env::remove_var(v);
        }
    }
}
