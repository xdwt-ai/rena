//! rena-server — 多租户/配额/集群协调层。
//!
//! 批 AB（ADR-AB2）首个真实模块：`auth`——BasicAuthUsers 实现 rena-fuseki
//! AuthPolicy（HTTP 面消费）。批 AI（ADR-AI2）第二模块：`acl`——DatasetAcl
//! 实现 rena-fuseki AclPolicy（tenant × user × dataset × op 授权，
//! fail-closed）。凭证哈希面（ADR-AI1）在 auth 模块（argon2id PHC 串）。
//! 批 AL（ADR-AL1）第三模块：`rate_limit`——RateLimiter（滑动窗口日志）
//! 实现 rena-fuseki RateLimitPolicy；批 AL（ADR-AL2）租户维度进 auth/acl
//! 双模块（VerifiedUser.tenant + 四元组授权键）。
//! 集群协调骨架与 per-tenant 配额面随后续批次。
//! 批 BY（ADR-BY4/BY7）：`stream_kafka`——Kafka 流适配层（rskafka 实现
//! rena-storage StreamSource）。解析面默认常驻（CLI 参数校验复用），
//! broker 适配器 `KafkaStreamSource` 随 `kafka` cargo feature 门控
//! （默认关——rskafka/tokio 可选依赖不进默认构建）。

pub mod acl;
pub mod auth;
/// 批 BU（ADR-BU6/BU7）：遗留 raft 0.7.0 集群装配（opt-in `legacy-raft`，默认关闭）
#[rustfmt::skip]
#[cfg(feature = "legacy-raft")]
pub mod cluster;
pub mod rate_limit;
/// 批 BY（ADR-BY4/BY7）：Kafka 流适配层（解析面常驻 + 适配器 feature 门控）
pub mod stream_kafka;

pub use acl::DatasetAcl;
pub use auth::BasicAuthUsers;
#[cfg(feature = "legacy-raft")]
pub use cluster::{ClusterConfig, RaftDataset};
pub use rate_limit::RateLimiter;
#[cfg(feature = "kafka")]
pub use stream_kafka::KafkaStreamSource;
pub use stream_kafka::{parse_stream_spec, KafkaStreamConfig, StreamFormatCli, StreamFromCli};
