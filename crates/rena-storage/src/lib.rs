//! rena-storage — 存储抽象 trait + 单机引擎（P0：内存三索引 + Node 表，租户贯穿）

/// 批 BV（ADR-BV1~BV6）：备份恢复 PITR——RNBK 封套 + 增量段转写
///（零 `raft`/`protobuf`/`slog` 依赖；单机备份/恢复开箱即用，集群段经
/// `ClusterLogDecoder` SPI 接入，wasm32 仍不编入）
#[cfg(not(target_arch = "wasm32"))]
pub mod backup;
#[cfg(not(target_arch = "wasm32"))]
pub mod bulk_load;
/// 通用复制存储原语（零 `raft`/`protobuf`/`slog` 依赖，供共识引擎 SPI 复用）
#[cfg(not(target_arch = "wasm32"))]
pub mod cluster_core;
pub mod cold;
pub mod dataset;
pub mod disk;
pub mod error;
mod graph_gen;
/// 批 AH（ADR-AH1）+ 批 AK（ADR-AK1/AK2）：HNSW 近似 kNN 索引（向量·其二/其三
/// ——确定性建图 + Alg 4 启发式邻选 + 墓碑软删 + sidecar 持久化）
pub mod hnsw;
pub mod ifa;
pub mod index;
pub mod memory;
pub mod memory_budget;
pub mod node;
pub mod page;
/// 批 BU（ADR-BU2/BU7）：集群阶段 1——raft log 存储适配层（feature "raft"，
/// 单机/wasm32 构建零触及）
#[rustfmt::skip]
#[cfg(feature = "raft")]
pub mod raft;
pub mod registry;
mod registry_types;
pub mod rls;
mod stats_builder;
mod stats_collect;
mod stats_pos_exact;
pub mod stats_sketch;
/// 批 BY（ADR-BY1~BY3）：流式摄入——StreamSource trait + 摄入管线
/// （死信图/游标控制图同事务 exactly-once + 推理 hook 注入面；引擎零网络
/// 依赖，Kafka 适配器归 rena-server 装配层）
pub mod stream;
pub mod tx;
pub mod v8;
pub mod wal;
/// 批 BN（ADR-BN1）：wasm32 粗粒度堆增长分配器——V8 memory.grow 拷贝风暴
/// 根治（首次大批装载 43-66s → 复用装载量级；仅 wasm32 编入，native 零变化）
#[cfg(target_arch = "wasm32")]
pub mod wasm_alloc;

/// 批 BN：wasm32 全局分配器挂载（粗粒度 128MB 堆扩展步长）。
/// native 全平台不编入；rena-wasm 侧不得再声明 `#[global_allocator]`（链接冲突）
#[cfg(target_arch = "wasm32")]
#[global_allocator]
static WASM_ALLOC: wasm_alloc::WasmBulkGrowAlloc = wasm_alloc::WasmBulkGrowAlloc;

pub use dataset::{
    Dataset, Graph, GraphPredicateStats, GraphTarget, IdScanMorsel, MorselCursor, NativeReadHandle,
    NodeId, PredObjectRangeCursor, PredObjectTagMask, PredicateStat, PreparedWriteBatch,
    RawIdCursor, RawPredObjCursor, RawPredicateStats, RawTripleCursor, ReadOnlySnapshot,
    ReadPatternId, ReadPatternSet, ResolvedGraphId, ResolvedGraphPred, ResolvedTermId,
    SnapshotTicket, TenantId, TermCursor, WriteTx, MAX_TRACKED_READ_PATTERNS, MORSEL_BATCH_CAP,
};
pub use index::DEFAULT_GRAPH;
// 批 BU：下游（rena-server 集群桥接）写路径类型直达（rena-rdf 传递依赖转出）
// 批 BZ：钉扎上限常量直达（装配层 HTTP 面/指标消费）
#[cfg(not(target_arch = "wasm32"))]
pub use bulk_load::{
    bulk_load_v8, BulkLoadConfig, BulkLoadFormat, BulkLoadPhaseTimings, BulkLoadReport,
    BulkLoadVerify,
};
pub use cold::seek::{SeekIndexKind, SeekableKeyCursor};
pub use cold::{
    ColdMemoryStats, ColdReadMode, DEFAULT_COLD_CACHE_MAX_BYTES, DEFAULT_COLD_FREEZE_THRESHOLD,
};
pub use disk::{DiskDataset, DiskOptions, MAX_PINNED_SNAPSHOTS};
pub use memory_budget::{
    MemoryBudgetOverrides, MemoryBudgetPlan, DEFAULT_AUX_CACHE_MAX_MB,
    DEFAULT_DICT_LOGGED_MAX_ENTRIES, DEFAULT_GLOBAL_QUERY_MEMORY_MB, DEFAULT_IFA_CACHE_MAX_BYTES,
    DEFAULT_RDF12_CACHE_MAX_BYTES, DEFAULT_RDF12_FREEZE_THRESHOLD, DEFAULT_WAL_CHECKPOINT_BYTES,
    DEFAULT_WAL_CHECKPOINT_MB, MIN_MEMORY_BUDGET_MB,
};
pub use node::{
    DictColdOptions, NodeCacheOptions, NodeMemoryStats, DEFAULT_DICT_CACHE_MAX_BYTES,
    DEFAULT_DICT_FORWARD_CACHE_MAX_BYTES, DEFAULT_DICT_FREEZE_THRESHOLD,
    DEFAULT_DICT_STR_INDEX_CACHE_MAX_BYTES, DEFAULT_PAGE_CACHE_MAX_BYTES,
};
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub use v8::legacy_fixture::{export_legacy_raft_ops_for_tests, write_legacy_dir_for_tests};
pub use v8::{V8StorageStats, VerifyOnOpenMode};
// 批 BV：备份/恢复入口直达（CLI restore / fuseki 备份端点消费面）
#[cfg(not(target_arch = "wasm32"))]
pub use backup::{restore_from_file, BackupInfo};
pub use error::StorageError;
pub use hnsw::{HnswIndex, HnswParams, HnswPayloadCodec, SplitMix64};
pub use memory::MemoryDataset;
pub use registry::{
    discover_branches_in_dataset, is_valid_backup_filename, is_valid_dataset_name, BackupOutcome,
    CompactOutcome, DatasetBackupHook, DatasetCleanupHook, DatasetCompactHook,
    DatasetDeleteGuardHook, DatasetInfo, DatasetRegistry, DatasetRegistryError,
    RegistryDatasetFactory,
};
pub use rena_rdf::{NamedNode, Quad};
pub use rls::{
    parse_marking_header_value, CompiledMarkingMask, CompiledResourceRequirement,
    CompiledSnapshotFilter, PrincipalMarkings, RlsFilteredDataset, RlsFilteredGraph,
    RlsPrincipalTier, RlsReadPlan, RowSecurityFilterPort, UnsupportedWriteTx,
};
pub use stats_sketch::{
    dense_d_ordinal, encode_inline_term_for_sketch, InlineRangeHistogram, ObjectMcvEntry,
    PredicateObjectSketch, RawInlineSketch, RawSpaceSaving, STATS_HIST_BUCKETS,
    STATS_HIST_RESERVOIR, STATS_MCV_K,
};
// 批 BY：流摄入公开面（装配层——rena-server Kafka 适配/rena 装配消费）
pub use stream::{
    control_graph_iri, cursor_node_iri, deadletter_graph_iri, deadletter_node_iri, ReasoningHook,
    StreamBatchStats, StreamFormat, StreamFrom, StreamIngestor, StreamRecord, StreamSource,
    DEFAULT_STREAM_BATCH_SIZE, MAX_DEADLETTER_PAYLOAD, STREAM_NS, STREAM_VOCAB,
};

/// Explicit opt-in v6 candidate; default legacy Dataset/Runtime unchanged.
#[rustfmt::skip]
#[cfg(feature = "generation-gc-foundation")]
#[path = "generation_gc_candidate/mod.rs"]
pub mod generation_gc_candidate;
