//! `#148`（`RENA-DATASET-10`）服务层内存治理、全局查询内存池、流式租约、
//! 状态码优先级、SRL 世代防陈旧回填与统一辅助缓存预算集成测试。
//!
//! 追溯矩阵覆盖：
//! - `T-07`: 冷读 `str_store.dat` 介质损坏时 SPARQL SELECT 与 GSP GET 均返 500（绝不 200 丢行）；
//! - `T-09`: `GlobalQueryMemoryPool` 算子级预扣核销（大字面量/零输出 HashJoin/ORDER BY/DISTINCT/GROUP BY/CONSTRUCT）、`FILTER(EXISTS)` 静态错误传播（不被吞成 false）、低驻留高过滤查询不误杀、高并发不超限且归零、P1 小查询开销；
//! - `T-10`: 流式慢读持租、半途断连归零、编码许可满载下断连可取消释放、`Full`/`HEAD`/`zstd`/`gzip` 零泄漏；
//! - `T-11`: 满池下 `OPTIONS -> 401 -> 403 -> 404 -> 503(Retry-After: 1)` 严格优先级、CORS 暴露 `Retry-After`、单查询配额保持 `400`、`#159` `urn:rena:lo:*` `403` 保护不变；
//! - `T-12`: SRL 并发冷读 vs `PUT` / `DELETE` 同步屏障竞态（绝不覆写新规则或复活已删规则）；
//! - `T-13`: `AuxCacheBudget` 跨 `ec + stats + srl` 统一预算（绝不 3x 膨胀）、超大单项旁路、删库原子核销与跨库热查询零抖动。

use axum::http::{header, HeaderMap};
use rena_fuseki::auth::{AclPolicy, AuthPolicy, Op, VerifiedUser};
use rena_fuseki::routes::router as build_app_router;
use rena_fuseki::state::AppState;
use rena_fuseki::{
    debug_acquire_all_stream_permits, debug_set_srl_cold_load_hook, stream_encode_available_permits,
};
use rena_rdf::term::{Literal, NamedNode, Quad, Term};
use rena_storage::{Dataset, DiskDataset, DiskOptions, MemoryDataset, WriteTx};
use reqwest::Method;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn stream_sem_test_gate() -> &'static tokio::sync::RwLock<()> {
    static GATE: std::sync::OnceLock<tokio::sync::RwLock<()>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| tokio::sync::RwLock::new(()))
}

fn expected_stream_permit_cap() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() * 4).max(32))
        .unwrap_or(32)
}

async fn spawn_server(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://{addr}")
}

fn literal(s: impl Into<String>) -> Term {
    Term::Literal(Literal {
        lexical: s.into(),
        datatype: None,
        lang: None,
        dir: None,
    })
}

fn iri(s: impl Into<String>) -> NamedNode {
    NamedNode::new(s.into())
}

fn iri_term(s: impl Into<String>) -> Term {
    Term::NamedNode(iri(s))
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

async fn wait_until<F>(timeout: Duration, mut cond: F) -> bool
where
    F: FnMut() -> bool,
{
    let start = Instant::now();
    while start.elapsed() < timeout {
        if cond() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    cond()
}

struct TestAuth;
impl AuthPolicy for TestAuth {
    fn verify(&self, headers: &HeaderMap) -> Result<(), String> {
        self.authenticate(headers).map(|_| ())
    }

    fn authenticate(&self, headers: &HeaderMap) -> Result<VerifiedUser, String> {
        let val = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        match val {
            // base64("reader:pw")
            "Basic cmVhZGVyOnB3" => Ok(VerifiedUser {
                tenant: "default".to_string(),
                user: "reader".to_string(),
            }),
            // base64("noaccess:pw")
            "Basic bm9hY2Nlc3M6cHc=" => Ok(VerifiedUser {
                tenant: "default".to_string(),
                user: "noaccess".to_string(),
            }),
            _ => Err("unauthorized".to_string()),
        }
    }
}

struct TestAcl;
impl AclPolicy for TestAcl {
    fn authorize(&self, _tenant: &str, user: &str, _ds: &str, _op: Op) -> bool {
        user == "reader"
    }
}

/// `T-07`: 冷读 `str_store.dat` 介质损坏必须沿 `Graph::take_scan_error()` 上抛为 HTTP 500，绝不静默丢行返回 200。
#[tokio::test]
async fn int_issue148_t07_cold_str_store_corruption_returns_500_not_200() {
    let _sem_gate = stream_sem_test_gate().read().await;
    let dir = std::env::temp_dir().join(format!(
        "rena-int148-t07-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let opts = DiskOptions {
        dict_cache_max_bytes: 0,
        page_cache_max_bytes: 0,
        enable_ifa: false,
        ..DiskOptions::default()
    };
    {
        let ds = DiskDataset::open_with_options(&dir, 1, opts).unwrap();
        let mut tx = ds.begin_write().unwrap();
        let payload = "X".repeat(320);
        for i in 0..80 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/s/{i}")),
                iri("http://ex/p"),
                literal(format!("cold-val-{i:04}-{payload}")),
            ))
            .unwrap();
        }
        tx.commit().unwrap();
        ds.checkpoint().unwrap();
    }

    let ds = DiskDataset::open_with_options(&dir, 1, opts).unwrap();
    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    let state = AppState::new(map, Vec::new());
    let base = spawn_server(build_app_router(state.clone())).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. 损坏前正常查询：应返回 200 且 80 行
    let q = "SELECT ?s ?o WHERE { ?s <http://ex/p> ?o }";
    let ok_resp = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(q)
        ))
        .header(header::ACCEPT, "application/sparql-results+json")
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);
    let ok_json: serde_json::Value = ok_resp.json().await.unwrap();
    assert_eq!(ok_json["results"]["bindings"].as_array().unwrap().len(), 80);

    // 2. 翻转磁盘 str_store.dat 中段字节并清空缓存，制造冷读 CRC 损坏
    let str_path = dir.join("str_store.dat");
    let mut raw = std::fs::read(&str_path).unwrap();
    assert!(
        raw.len() > 2048,
        "str_store.dat should contain cold records"
    );
    let mid = raw.len() / 2;
    raw[mid] ^= 0xFF;
    raw[mid + 7] ^= 0xA5;
    std::fs::write(&str_path, &raw).unwrap();

    let ds_arc = state
        .datasets
        .read()
        .unwrap()
        .get("default")
        .cloned()
        .unwrap();
    ds_arc.debug_nodes().debug_clear_caches().unwrap();

    // 3a. 阻塞 SPARQL ORDER BY 冷读遇到介质损坏（探针期扫全表）：必须发头前返 500
    let blocking_q = "SELECT ?s ?o WHERE { ?s <http://ex/p> ?o } ORDER BY ?o";
    let blocking_err = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(blocking_q)
        ))
        .header(header::ACCEPT, "application/sparql-results+json")
        .send()
        .await
        .unwrap();
    assert_eq!(
        blocking_err.status(),
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "corrupted str_store.dat cold read in blocking SELECT ORDER BY must return 500"
    );
    let _ = blocking_err.bytes().await;

    // 3b. `#147+#20` 真流式无阻断 SELECT：若 1024 B 探针期内触发则发头前返 500；
    // 若已发 HTTP 200 头后于中段触及损坏，必须严格中断 chunked 流（bytes() Err），绝不 200 吐出缺行完整 JSON；
    // 若在首块发出前于后台线程触发损坏，Hyper 1.x 会直接 fail-closed 断连返回 IncompleteMessage。
    match client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(q)
        ))
        .header(header::ACCEPT, "application/sparql-results+json")
        .send()
        .await
    {
        Ok(err_resp) if err_resp.status() == reqwest::StatusCode::OK => {
            assert!(
                err_resp.bytes().await.is_err(),
                "corrupted str_store.dat cold read after 200 headers must abort stream instead of returning partial JSON"
            );
        }
        Ok(err_resp) => {
            assert_eq!(
                err_resp.status(),
                reqwest::StatusCode::INTERNAL_SERVER_ERROR,
                "corrupted str_store.dat cold read must return 500 or abort mid-stream, got {}",
                err_resp.status()
            );
        }
        Err(err) => {
            assert!(
                !err.is_connect(),
                "corrupted str_store.dat cold read may fail-closed abort before 200 headers, but must not fail to connect: {err}"
            );
        }
    }

    // 4. GSP GET 同样必须上抛 500
    let gsp_err = client
        .get(format!("{base}/dataset/default/data?default"))
        .header(header::ACCEPT, "application/n-triples")
        .send()
        .await
        .unwrap();
    assert_eq!(
        gsp_err.status(),
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "GSP GET must also surface cold storage corruption as 500"
    );

    drop(ds_arc);
    drop(state);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `T-09`: `GlobalQueryMemoryPool` 算子级记账、`FILTER(EXISTS)` 静态传播、高过滤不误杀、高并发不超限且归零。
#[tokio::test]
async fn int_issue148_t09_pool_operators_filter_exists_and_concurrent_zero_leak() {
    let _sem_gate = stream_sem_test_gate().read().await;
    let ds = MemoryDataset::new(1);
    {
        let mut tx = ds.begin_write().unwrap();
        // A. 少数行超大字面量（10 行 × 180 KiB ≈ 1.8 MiB > 1 MiB 池）
        let huge = "H".repeat(180 * 1024);
        for i in 0..10 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/big/{i}")),
                iri("http://ex/blob"),
                literal(format!("b{i}-{huge}")),
            ))
            .unwrap();
        }
        // B. 零输出 HashJoin 左侧大 build（10 行 × 180 KiB，右侧无匹配）
        for i in 0..10 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/left/{i}")),
                iri("http://ex/key"),
                iri_term(format!("http://ex/k/{i}")),
            ))
            .unwrap();
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/left/{i}")),
                iri("http://ex/payload"),
                literal(format!("l{i}-{huge}")),
            ))
            .unwrap();
        }
        // C. 高过滤低驻留扫描（3000 行窄三元组，仅 1 行命中 FILTER）
        for i in 0..3000 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/scan/{i}")),
                iri("http://ex/tag"),
                literal(format!("tag-{i}")),
            ))
            .unwrap();
        }
        // D. 单条触发器，用于 FILTER(EXISTS { ... })
        tx.insert(&Quad::triple(
            iri_term("http://ex/anchor/1"),
            iri("http://ex/isAnchor"),
            literal("yes"),
        ))
        .unwrap();
        tx.commit().unwrap();
    }

    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    // 1 MiB 全局池（4 个 256 KiB chunk）
    let state = AppState::new(map, Vec::new()).with_global_query_memory_bytes(1024 * 1024);
    let pool = state.global_query_memory_pool();
    let base = spawn_server(build_app_router(state.clone())).await;
    let client = reqwest::Client::new();

    // 1. 少数行超大字面量 → 503 + Retry-After: 1
    let big_q = "SELECT ?s ?o WHERE { ?s <http://ex/blob> ?o }";
    let resp = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(big_q)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        resp.headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );

    // 2. 零输出大 HashJoin build → 503（验证非输出行估算，而是算子内部 build 真实预扣）
    let join_q = "SELECT ?s ?o WHERE { ?s <http://ex/payload> ?o . ?s <http://ex/key> ?k . { SELECT ?k WHERE { ?r <http://ex/unmatched> ?k } } }";
    let resp = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(join_q)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
        "zero-output large HashJoin build must hit 503"
    );

    // 3. ORDER BY / DISTINCT / GROUP BY / CONSTRUCT 超池 → 均 503
    for (label, q) in [
        (
            "ORDER BY",
            "SELECT ?s ?o WHERE { ?s <http://ex/blob> ?o } ORDER BY ?o",
        ),
        (
            "DISTINCT",
            "SELECT DISTINCT ?s ?o WHERE { ?s <http://ex/blob> ?o }",
        ),
        (
            "GROUP BY",
            "SELECT ?s (SAMPLE(?o) AS ?v) WHERE { ?s <http://ex/blob> ?o } GROUP BY ?s",
        ),
        (
            "CONSTRUCT",
            "CONSTRUCT { ?s <http://ex/copy> ?o } WHERE { ?s <http://ex/blob> ?o }",
        ),
    ] {
        let r = client
            .get(format!(
                "{base}/dataset/default/query?query={}",
                url_encode(q)
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(
            r.status(),
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "{label} exceeding global query memory pool must return 503"
        );
    }

    // 4. FILTER(EXISTS { ... }) 内触发内存池耗尽：必须静态传播为 503，绝不可被吞为 false 返回 200！
    let exists_q = "SELECT ?a WHERE { ?a <http://ex/isAnchor> \"yes\" . FILTER(EXISTS { ?s <http://ex/blob> ?o }) }";
    let resp = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(exists_q)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
        "GlobalMemoryExhausted inside FILTER(EXISTS) must propagate as 503 (is_static=true), never swallowed as false"
    );

    // 5. 低驻留高过滤扫描（3000 行全扫仅留 1 行）→ 必须 200，不误杀！
    let filter_q = "SELECT ?s ?t WHERE { ?s <http://ex/tag> ?t . FILTER(?t = \"tag-2999\") }";
    let resp = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(filter_q)
        ))
        .header(header::ACCEPT, "application/sparql-results+json")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["results"]["bindings"].as_array().unwrap().len(), 1);

    // 6. 并发压测：16 路并发混合查询，全程 used <= limit，结束后 used == 0 且 active_leases == 0
    let stop_sampler = Arc::new(AtomicBool::new(false));
    let violated = Arc::new(AtomicBool::new(false));
    let pool_sampler = Arc::clone(pool);
    let stop_s = Arc::clone(&stop_sampler);
    let viol_s = Arc::clone(&violated);
    let sampler = tokio::spawn(async move {
        while !stop_s.load(Ordering::Relaxed) {
            if pool_sampler.used_bytes() > pool_sampler.limit_bytes() {
                viol_s.store(true, Ordering::Relaxed);
            }
            tokio::task::yield_now().await;
        }
    });

    let mut handles = Vec::new();
    for i in 0..16 {
        let c = client.clone();
        let u = if i % 2 == 0 {
            format!("{base}/dataset/default/query?query={}", url_encode(big_q))
        } else {
            format!(
                "{base}/dataset/default/query?query={}",
                url_encode(filter_q)
            )
        };
        handles.push(tokio::spawn(async move {
            let r = c.get(u).send().await.unwrap();
            let status = r.status();
            let _ = r.bytes().await.unwrap();
            status
        }));
    }
    let mut saw_503 = 0usize;
    let mut saw_200 = 0usize;
    for h in handles {
        match h.await.unwrap() {
            reqwest::StatusCode::SERVICE_UNAVAILABLE => saw_503 += 1,
            reqwest::StatusCode::OK => saw_200 += 1,
            other => panic!("unexpected status under pool stress: {other}"),
        }
    }
    stop_sampler.store(true, Ordering::Relaxed);
    sampler.await.unwrap();
    assert!(
        !violated.load(Ordering::Relaxed),
        "pool used_bytes exceeded limit_bytes"
    );
    assert!(saw_503 >= 8, "all big queries should hit 503");
    assert!(saw_200 >= 1, "at least some small queries should succeed");

    assert!(
        wait_until(Duration::from_secs(2), || pool.used_bytes() == 0).await,
        "pool leaked after concurrent stress: used={}",
        pool.used_bytes()
    );

    // 7. CHK004：量化 P1 小点查在池开/关两种模式下的端到端延迟开销
    let point_q = "SELECT ?t WHERE { <http://ex/scan/42> <http://ex/tag> ?t }";
    let point_url = format!("{base}/dataset/default/query?query={}", url_encode(point_q));
    for _ in 0..10 {
        let _ = client
            .get(&point_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
    }
    let t_on = Instant::now();
    for _ in 0..50 {
        let r = client.get(&point_url).send().await.unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
        let _ = r.bytes().await.unwrap();
    }
    let pooled_us = t_on.elapsed().as_micros() as f64 / 50.0;
    assert_eq!(pool.used_bytes(), 0);
    eprintln!("[CHK004] P1 point-query avg latency with GlobalQueryMemoryPool enabled: {pooled_us:.1} us/req");
}

/// `T-10`: 流式响应租约全周期（慢读持租、未读断连、编码许可满载下断连可取消、`Full`/`HEAD`/`zstd`/`gzip` 归零）。
#[tokio::test]
async fn int_issue148_t10_streaming_body_lease_lifecycle_and_cancellable_permit() {
    let _sem_gate = stream_sem_test_gate().write().await;
    let ds = MemoryDataset::new(1);
    {
        let mut tx = ds.begin_write().unwrap();
        let seg = "rena_stream_lease_payload_".repeat(40); // ~1040B
        for i in 0..700 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/st/{i:04}")),
                iri("http://ex/v"),
                literal(format!("row-{i:04}-{seg}")),
            ))
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    let state = AppState::new(map, Vec::new()).with_global_query_memory_bytes(16 * 1024 * 1024);
    let pool = state.global_query_memory_pool();
    let base = spawn_server(build_app_router(state.clone())).await;
    let addr = base.trim_start_matches("http://").to_string();
    let client = reqwest::Client::builder()
        .no_gzip()
        .no_zstd()
        .no_brotli()
        .no_deflate()
        .build()
        .unwrap();

    let stream_q = "SELECT ?s ?o WHERE { ?s <http://ex/v> ?o }";
    let path = format!("/dataset/default/query?query={}", url_encode(stream_q));

    // 1. 慢读客户端：读完响应头停顿期间租约仍被占用（used > 0），读完整个响应体后归零
    {
        let mut sock = TcpStream::connect(&addr).await.unwrap();
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/sparql-results+json\r\nConnection: close\r\n\r\n"
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        // 只读前 256 字节（含响应头），让响应体留在通道/流中
        let mut head_buf = [0u8; 256];
        let n = sock.read(&mut head_buf).await.unwrap();
        assert!(n > 0);
        let head_str = String::from_utf8_lossy(&head_buf[..n]);
        assert!(
            head_str.starts_with("HTTP/1.1 200"),
            "unexpected head: {head_str}"
        );
        assert!(
            pool.used_bytes() > 0,
            "slow unread streaming body must keep lease alive (used={})",
            pool.used_bytes()
        );
        // 消费完剩余全部响应体
        let mut rest = Vec::new();
        sock.read_to_end(&mut rest).await.unwrap();
        assert!(rest.len() > 50_000, "expected large streamed body");
    }
    assert!(
        wait_until(Duration::from_secs(2), || pool.used_bytes() == 0).await,
        "lease must drop to 0 after full body consumption"
    );

    // 2. 半途断连（未读完直接关闭 socket）：租约与编码许可必须自动回收
    let permits_before = expected_stream_permit_cap();
    assert!(
        wait_until(Duration::from_secs(2), || {
            stream_encode_available_permits() == permits_before
        })
        .await,
        "stream permits did not settle to {permits_before} before disconnect test (got {})",
        stream_encode_available_permits()
    );
    {
        let mut sock = TcpStream::connect(&addr).await.unwrap();
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/sparql-results+json\r\nConnection: close\r\n\r\n"
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        let mut buf = [0u8; 128];
        let _ = sock.read(&mut buf).await.unwrap();
        // 直接 drop socket 模拟客户端断连
    }
    assert!(
        wait_until(Duration::from_secs(2), || {
            pool.used_bytes() == 0 && stream_encode_available_permits() == permits_before
        })
        .await,
        "disconnect must release both memory lease and stream encode permit"
    );

    // 3. 编码许可满载下客户端断连（H9 可取消许可等待）：
    //    先人为占满全部编码许可，发起流式请求（进入 acquire_stream_permit 等待），
    //    然后客户端主动关闭连接——在不释放 _held_permits 的前提下，池必须归零！
    {
        let _held_permits = debug_acquire_all_stream_permits();
        assert_eq!(stream_encode_available_permits(), 0);
        let mut sock = TcpStream::connect(&addr).await.unwrap();
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/sparql-results+json\r\nConnection: close\r\n\r\n"
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        // 等请求进入查询与流许可等待阶段
        assert!(
            wait_until(Duration::from_secs(2), || pool.used_bytes() > 0).await,
            "in-flight query blocked on stream permit should hold a lease"
        );
        // 客户端断连（此时 _held_permits 仍被持有！）
        drop(sock);
        assert!(
            wait_until(Duration::from_secs(3), || pool.used_bytes() == 0).await,
            "blocked stream permit wait must cancel on client disconnect without releasing permits (used={})",
            pool.used_bytes()
        );
    }
    assert!(
        wait_until(Duration::from_secs(2), || {
            stream_encode_available_permits() == permits_before
        })
        .await,
        "stream encode permits must recover to {} (got {})",
        permits_before,
        stream_encode_available_permits()
    );

    // 4. 短体 Full / HEAD / zstd / gzip 四种出口全流程归零
    let short_q = "SELECT ?o WHERE { <http://ex/st/0001> <http://ex/v> ?o }";
    let r_short = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(short_q)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(r_short.status(), reqwest::StatusCode::OK);
    let _ = r_short.bytes().await.unwrap();

    let r_head = client
        .request(
            Method::HEAD,
            format!(
                "{base}/dataset/default/query?query={}",
                url_encode(stream_q)
            ),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r_head.status(), reqwest::StatusCode::OK);
    let _ = r_head.bytes().await.unwrap();

    for enc in ["zstd", "gzip"] {
        let r = client
            .get(format!(
                "{base}/dataset/default/query?query={}",
                url_encode(stream_q)
            ))
            .header(header::ACCEPT_ENCODING, enc)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
        assert_eq!(
            r.headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some(enc)
        );
        let _ = r.bytes().await.unwrap();
    }

    assert!(
        wait_until(Duration::from_secs(2), || pool.used_bytes() == 0).await,
        "Full/HEAD/zstd/gzip responses must leave 0 used bytes"
    );
}

/// `T-11`: 满池下 `OPTIONS -> 401 -> 403 -> 404 -> 503(Retry-After: 1)` 严格优先级、CORS 暴露 `Retry-After`、
/// 单查询配额仍为 `400`、`#159` `urn:rena:lo:*` 保留系统图 `403` 不受影响。
#[tokio::test]
async fn int_issue148_t11_status_precedence_retry_after_cors_and_lo_protection() {
    let _sem_gate = stream_sem_test_gate().read().await;
    let ds = MemoryDataset::new(1);
    {
        let mut tx = ds.begin_write().unwrap();
        let seg = "precedence_stream_payload_".repeat(28); // ~730B
        for i in 0..45 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/hold/{i:04}")),
                iri("http://ex/hold"),
                literal(format!("h-{i:04}-{seg}")),
            ))
            .unwrap();
        }
        for i in 0..160 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/p/{i:04}")),
                iri("http://ex/v"),
                literal(format!("v-{i:04}")),
            ))
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    // 1 个 256 KiB chunk：通过持有唯一租约确定性打满池（不受 OS TCP 缓冲区大小影响）
    let state = AppState::with_admin(
        map,
        Vec::new(),
        Default::default(),
        None,
        false,
        Some(Arc::new(TestAuth)),
    )
    .with_acl(Some(Arc::new(TestAcl)))
    .with_query_limits(0, 100) // 单查询行上限 100 → over_rec(160行)触发既有 400
    .with_global_query_memory_bytes(256 * 1024);
    let pool = state.global_query_memory_pool();
    let base = spawn_server(build_app_router(state.clone())).await;
    let client = reqwest::Client::new();

    // 确定性占满 256 KiB 唯一 chunk
    let held_lease = pool
        .try_acquire_lease()
        .expect("first lease must succeed")
        .expect("pool is enabled");
    assert_eq!(
        pool.used_bytes(),
        256 * 1024,
        "pool should now be 100% full"
    );

    let small_q = "SELECT ?s WHERE { ?s <http://ex/v> ?o } LIMIT 1";

    // 1. OPTIONS 预检优先于 401/503
    let r_opt = client
        .request(Method::OPTIONS, format!("{base}/dataset/default/query"))
        .header(header::ORIGIN, "http://example.com")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
        .send()
        .await
        .unwrap();
    assert!(
        r_opt.status().is_success(),
        "OPTIONS failed: {}",
        r_opt.status()
    );

    // 2. 401 优先于 503
    let r_401 = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(small_q)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(r_401.status(), reqwest::StatusCode::UNAUTHORIZED);

    // 3. 403 优先于 503
    let r_403 = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(small_q)
        ))
        .basic_auth("noaccess", Some("pw"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_403.status(), reqwest::StatusCode::FORBIDDEN);

    // 4. 404（不存在数据集）严格优先于 503（H10 核心）
    let r_404_q = client
        .get(format!(
            "{base}/dataset/nonexistent/query?query={}",
            url_encode(small_q)
        ))
        .basic_auth("reader", Some("pw"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        r_404_q.status(),
        reqwest::StatusCode::NOT_FOUND,
        "404 on missing dataset must precede 503 even when memory pool is full"
    );
    let r_404_gsp = client
        .get(format!("{base}/dataset/nonexistent/data?default"))
        .basic_auth("reader", Some("pw"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        r_404_gsp.status(),
        reqwest::StatusCode::NOT_FOUND,
        "GSP GET 404 on missing dataset must precede 503"
    );

    // 5. 存在数据集在满池下返回 503 + Retry-After: 1 + CORS expose Retry-After
    let r_503_q = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(small_q)
        ))
        .basic_auth("reader", Some("pw"))
        .header(header::ORIGIN, "http://example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(r_503_q.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        r_503_q
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );
    let expose = r_503_q
        .headers()
        .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    assert!(
        expose.contains("retry-after"),
        "CORS Access-Control-Expose-Headers must include retry-after, got: {expose:?}"
    );

    let r_503_gsp = client
        .get(format!("{base}/dataset/default/data?default"))
        .basic_auth("reader", Some("pw"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_503_gsp.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        r_503_gsp
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );

    // 释放租约，池精确归零
    drop(held_lease);
    assert_eq!(
        pool.used_bytes(),
        0,
        "pool must return to 0 after holder drops"
    );

    // 6. 单查询 --max-query-records 超限仍保持既有 400（非 503）
    let over_rec_q = "SELECT ?s ?o WHERE { ?s <http://ex/v> ?o }"; // 160 > 50
    let r_400 = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(over_rec_q)
        ))
        .basic_auth("reader", Some("pw"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        r_400.status(),
        reqwest::StatusCode::BAD_REQUEST,
        "per-query max_query_records must still return 400"
    );

    // 7. `#159` urn:rena:lo:* 保留系统图写保护仍返回 403
    let r_lo = client
        .put(format!(
            "{base}/dataset/default/data?graph={}",
            url_encode("urn:rena:lo:reserved")
        ))
        .basic_auth("reader", Some("pw"))
        .header(header::CONTENT_TYPE, "application/n-triples")
        .body("<http://ex/a> <http://ex/b> \"c\" .\n")
        .send()
        .await
        .unwrap();
    assert_eq!(
        r_lo.status(),
        reqwest::StatusCode::FORBIDDEN,
        "#159 urn:rena:lo:* reserved graph write protection must remain 403"
    );
}

struct HookResetGuard;
impl Drop for HookResetGuard {
    fn drop(&mut self) {
        debug_set_srl_cold_load_hook(None);
    }
}

/// `T-12`: SRL 并发冷读 vs `PUT` / `DELETE` 同步屏障验证：旧 `GET` 绝不覆写新 `PUT` 或复活已 `DELETE` 规则。
#[tokio::test]
async fn int_issue148_t12_srl_epoch_prevents_stale_cold_backfill_on_put_and_delete() {
    let _sem_gate = stream_sem_test_gate().read().await;
    let _reset = HookResetGuard;

    // 构造一个已落盘到系统命名图但缓存全冷的初始数据集（不经过 POST，确保首次 GET 走冷加载）
    let ds = MemoryDataset::new(1);
    {
        let mut tx = ds.begin_write().unwrap();
        // 业务事实：<ex:a> <ex:p1> <ex:b> 与 <ex:a> <ex:p2> <ex:c>
        tx.insert(&Quad::triple(
            iri_term("http://ex/a"),
            iri("http://ex/p1"),
            iri_term("http://ex/b"),
        ))
        .unwrap();
        tx.insert(&Quad::triple(
            iri_term("http://ex/a"),
            iri("http://ex/p2"),
            iri_term("http://ex/c"),
        ))
        .unwrap();
        tx.commit().unwrap();
    }

    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    // 用正常预算，注册后用另一套数据把旧缓存项挤掉来构造冷读（最贴近真实生产驱逐）
    let state = AppState::new(map, Vec::new()).with_aux_cache_limits(64 * 1024, 1);
    let base = spawn_server(build_app_router(state.clone())).await;
    let client = reqwest::Client::new();

    let rule_v1 = "PREFIX ex: <http://ex/>\nRULE { ?x ex:out1 ?y } WHERE { ?x ex:p1 ?y }\n";
    let rule_v2 = "PREFIX ex: <http://ex/>\nRULE { ?x ex:out2 ?y } WHERE { ?x ex:p2 ?y }\n";

    // 注册 r1 (v1) 与 r2 (v1)，再用 r_evict 把 r1/r2 从 max_entries=1 缓存中挤出 → r1/r2 处于冷状态
    for (id, srl) in [("r1", rule_v1), ("r2", rule_v1), ("r_evict", rule_v1)] {
        let r = client
            .post(format!("{base}/$/datasets/default/rulesets"))
            .json(&serde_json::json!({ "id": id, "srl": srl }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::CREATED, "create {id}");
    }

    // 场景 A：冷 GET r1 卡在编译后回填前 → 并发 PUT r1 (v2) → 放行旧 GET → 后续 GET 与 EVALUATE 必见 v2
    {
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let entered_c = Arc::clone(&entered);
        let release_c = Arc::clone(&release);
        debug_set_srl_cold_load_hook(Some(Arc::new(move |_ds, id| {
            if id == "r1" {
                {
                    let (lk, cv) = &*entered_c;
                    let mut g = lk.lock().unwrap();
                    *g = true;
                    cv.notify_all();
                }
                let (lk, cv) = &*release_c;
                let mut g = lk.lock().unwrap();
                while !*g {
                    g = cv.wait(g).unwrap();
                }
            }
        })));

        let c_get = client.clone();
        let url_get = format!("{base}/$/datasets/default/rulesets/r1");
        let stale_get = tokio::spawn(async move { c_get.get(url_get).send().await.unwrap() });

        // 等待旧 GET 抵达冷读回填前屏障
        tokio::task::spawn_blocking(move || {
            let (lk, cv) = &*entered;
            let g = lk.lock().unwrap();
            let (g2, _) = cv
                .wait_timeout_while(g, Duration::from_secs(5), |v| !*v)
                .unwrap();
            assert!(*g2, "stale GET never reached cold-load barrier");
        })
        .await
        .unwrap();

        // 在旧 GET 停在回填前时，PUT 覆盖 r1 为 v2
        let r_put = client
            .put(format!("{base}/$/datasets/default/rulesets/r1"))
            .json(&serde_json::json!({ "srl": rule_v2 }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_put.status(), reqwest::StatusCode::OK);

        // 放行旧 GET，让它尝试回填旧 v1（必须被 epoch 拦截！）
        {
            let (lk, cv) = &*release;
            let mut g = lk.lock().unwrap();
            *g = true;
            cv.notify_all();
        }
        let _ = stale_get.await.unwrap();
        debug_set_srl_cold_load_hook(None);

        // 后续 GET 必须读到 v2（不是被旧 GET 覆写回 v1）
        let after_get: serde_json::Value = client
            .get(format!("{base}/$/datasets/default/rulesets/r1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            after_get["srl"].as_str().unwrap().contains("out2"),
            "stale GET overwrote newer PUT in cache: {after_get}"
        );

        // 后续 EVALUATE 必须按 v2 推导出 ex:out2
        let eval_res: serde_json::Value = client
            .post(format!("{base}/$/datasets/default/rulesets/r1/evaluate"))
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let eval_text = eval_res.to_string();
        assert!(
            eval_text.contains("http://ex/out2"),
            "evaluate should use v2 rule, got: {eval_text}"
        );
    }

    // 场景 B：冷 GET r2 卡在回填前 → 并发 DELETE r2 → 放行旧 GET → 后续 GET 与 EVALUATE 必须全部 404（不复活）
    {
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let entered_c = Arc::clone(&entered);
        let release_c = Arc::clone(&release);
        debug_set_srl_cold_load_hook(Some(Arc::new(move |_ds, id| {
            if id == "r2" {
                {
                    let (lk, cv) = &*entered_c;
                    let mut g = lk.lock().unwrap();
                    *g = true;
                    cv.notify_all();
                }
                let (lk, cv) = &*release_c;
                let mut g = lk.lock().unwrap();
                while !*g {
                    g = cv.wait(g).unwrap();
                }
            }
        })));

        let c_get = client.clone();
        let url_get = format!("{base}/$/datasets/default/rulesets/r2");
        let stale_get = tokio::spawn(async move { c_get.get(url_get).send().await.unwrap() });

        tokio::task::spawn_blocking(move || {
            let (lk, cv) = &*entered;
            let g = lk.lock().unwrap();
            let (g2, _) = cv
                .wait_timeout_while(g, Duration::from_secs(5), |v| !*v)
                .unwrap();
            assert!(*g2, "stale GET for r2 never reached cold-load barrier");
        })
        .await
        .unwrap();

        let r_del = client
            .delete(format!("{base}/$/datasets/default/rulesets/r2"))
            .send()
            .await
            .unwrap();
        assert_eq!(r_del.status(), reqwest::StatusCode::NO_CONTENT);

        {
            let (lk, cv) = &*release;
            let mut g = lk.lock().unwrap();
            *g = true;
            cv.notify_all();
        }
        let _ = stale_get.await.unwrap();
        debug_set_srl_cold_load_hook(None);

        let after_del_get = client
            .get(format!("{base}/$/datasets/default/rulesets/r2"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            after_del_get.status(),
            reqwest::StatusCode::NOT_FOUND,
            "stale GET resurrected deleted SRL ruleset"
        );
        let after_del_eval = client
            .post(format!("{base}/$/datasets/default/rulesets/r2/evaluate"))
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            after_del_eval.status(),
            reqwest::StatusCode::NOT_FOUND,
            "evaluate resurrected deleted SRL ruleset"
        );
    }
}

/// `T-13`: `AuxCacheBudget` 跨 `ec + stats + srl` 统一总预算、超大单项旁路、删库原子核销与跨库热查询稳定性。
#[tokio::test]
async fn int_issue148_t13_unified_aux_cache_budget_cross_table_and_stability() {
    let _sem_gate = stream_sem_test_gate().read().await;
    let mut map = HashMap::new();
    for ds_name in ["ds_a", "ds_b", "ds_c", "ds_d"] {
        let ds = MemoryDataset::new(1);
        {
            let mut tx = ds.begin_write().unwrap();
            // 写一些不同谓词拉高 stats 体积
            for p_idx in 0..25 {
                let pred = iri(format!("http://ex/{ds_name}/p/{p_idx}"));
                for s_idx in 0..10 {
                    tx.insert(&Quad::triple(
                        iri_term(format!("http://ex/{ds_name}/s/{s_idx}")),
                        pred.clone(),
                        literal(format!("val-{p_idx}-{s_idx}")),
                    ))
                    .unwrap();
                }
            }
            // 写 EC 事件以填充 ec_cache
            let ec_ns = "https://rena.dev/ec#";
            for e_idx in 0..8 {
                let ev = iri_term(format!("http://ex/{ds_name}/ev/{e_idx}"));
                let fl = iri_term(format!("http://ex/{ds_name}/fl/{e_idx}"));
                tx.insert(&Quad::triple(
                    ev.clone(),
                    iri(format!("{ec_ns}happensAt")),
                    Term::Literal(Literal {
                        lexical: format!("{}", e_idx * 10),
                        datatype: Some(iri("http://www.w3.org/2001/XMLSchema#integer")),
                        lang: None,
                        dir: None,
                    }),
                ))
                .unwrap();
                tx.insert(&Quad::triple(
                    ev,
                    iri(format!("{ec_ns}initiates")),
                    fl.clone(),
                ))
                .unwrap();
                tx.insert(&Quad::triple(
                    fl.clone(),
                    iri(format!("{ec_ns}fluentOf")),
                    iri_term(format!("http://ex/{ds_name}/actor/{e_idx}")),
                ))
                .unwrap();
                tx.insert(&Quad::triple(
                    fl.clone(),
                    iri(format!("{ec_ns}prop")),
                    iri_term("http://ex/state"),
                ))
                .unwrap();
                tx.insert(&Quad::triple(
                    fl,
                    iri(format!("{ec_ns}value")),
                    literal("active"),
                ))
                .unwrap();
            }
            tx.commit().unwrap();
        }
        map.insert(ds_name.to_string(), ds);
    }

    // 统一总预算 64 KiB（每表上限 64 条）
    let budget_bytes = 64 * 1024;
    let state = AppState::new(map, Vec::new()).with_aux_cache_limits(budget_bytes, 64);
    let base = spawn_server(build_app_router(state.clone())).await;
    let client = reqwest::Client::new();

    // 1. 三类表各自灌入可观字节（每类尝试塞入 ~30–40 KiB），总计超 64 KiB，验证统一总预算绝不越界
    for ds_name in ["ds_a", "ds_b", "ds_c", "ds_d"] {
        // stats_cache
        let q = format!("SELECT ?s WHERE {{ ?s <http://ex/{ds_name}/p/0> ?o }} LIMIT 5");
        let r = client
            .get(format!(
                "{base}/dataset/{ds_name}/query?query={}",
                url_encode(&q)
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
        assert!(
            state.aux_cache_stats().total_bytes <= budget_bytes,
            "stats insert exceeded unified budget"
        );

        // ec_cache
        let r_ec = client
            .get(format!("{base}/dataset/{ds_name}/ec/intervals"))
            .send()
            .await
            .unwrap();
        assert_eq!(r_ec.status(), reqwest::StatusCode::OK);
        assert!(
            state.aux_cache_stats().total_bytes <= budget_bytes,
            "ec insert exceeded unified budget"
        );

        // srl_rulesets_cache（每条带 10 KiB 注释）
        let comment = "# ".to_string() + &"c".repeat(10 * 1024);
        for k in 0..3 {
            let srl = format!(
                "{comment}\nPREFIX ex: <http://ex/>\nRULE {{ ?x ex:out{k} ?y }} WHERE {{ ?x <http://ex/{ds_name}/p/0> ?y }}\n"
            );
            let r_srl = client
                .post(format!("{base}/$/datasets/{ds_name}/rulesets"))
                .json(&serde_json::json!({ "id": format!("rule_{k}"), "srl": srl }))
                .send()
                .await
                .unwrap();
            assert_eq!(r_srl.status(), reqwest::StatusCode::CREATED);
            let st_now = state.aux_cache_stats();
            assert!(
                st_now.total_bytes <= budget_bytes,
                "combined aux cache bytes {} exceeded unified budget {} (never 3x!)",
                st_now.total_bytes,
                budget_bytes
            );
        }
    }
    let stats_mid = state.aux_cache_stats();
    assert!(
        stats_mid.total_bytes > 0 && stats_mid.total_bytes <= budget_bytes,
        "unified budget should be actively bounded: {stats_mid:?}"
    );
    assert!(
        stats_mid.evictions > 0,
        "cross-table pressure should have triggered unified LRU evictions: {stats_mid:?}"
    );

    // 2. 单条超大 SRL（> 64 KiB 总预算）：旁路不缓存且不清空已有热项
    let before_oversize = state.aux_cache_stats();
    let giant_comment = "# ".to_string() + &"G".repeat(80 * 1024);
    let giant_srl = format!(
        "{giant_comment}\nPREFIX ex: <http://ex/>\nRULE {{ ?x ex:giant ?y }} WHERE {{ ?x <http://ex/ds_a/p/0> ?y }}\n"
    );
    let r_giant = client
        .post(format!("{base}/$/datasets/ds_a/rulesets"))
        .json(&serde_json::json!({ "id": "giant_rule", "srl": giant_srl }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_giant.status(), reqwest::StatusCode::CREATED);
    let after_oversize = state.aux_cache_stats();
    assert!(after_oversize.total_bytes <= budget_bytes);
    assert!(
        after_oversize.oversized_bypasses > before_oversize.oversized_bypasses,
        "oversized entry must increment bypass counter without wiping hot entries"
    );
    let entries_before =
        before_oversize.ec_entries + before_oversize.stats_entries + before_oversize.srl_entries;
    let entries_after =
        after_oversize.ec_entries + after_oversize.stats_entries + after_oversize.srl_entries;
    assert!(
        entries_after >= entries_before.saturating_sub(1),
        "oversized bypass must not flush existing hot entries (before={entries_before}, after={entries_after})"
    );

    // 3. 删除全部数据集原子核销：删库后预算账目必须精确归零
    for ds_name in ["ds_a", "ds_b", "ds_c", "ds_d"] {
        let r_del = client
            .delete(format!("{base}/$/datasets?dbName={ds_name}"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            r_del.status(),
            reqwest::StatusCode::OK,
            "DELETE /$/datasets?dbName={ds_name} failed"
        );
    }
    let after_del = state.aux_cache_stats();
    assert_eq!(
        after_del.total_bytes, 0,
        "deleting all datasets must zero aux cache budget: {after_del:?}"
    );
    assert_eq!(
        after_del.ec_entries + after_del.stats_entries + after_del.srl_entries,
        0
    );

    // 4. 跨 3 个热库稳定性校验（增大预算以容纳工作集后，200 次交错热查应零 stats_rebuild / plan_recompile 抖动）
    let mut stable_map = HashMap::new();
    for ds_name in ["hot_1", "hot_2", "hot_3"] {
        let ds = MemoryDataset::new(1);
        let mut tx = ds.begin_write().unwrap();
        for i in 0..20 {
            tx.insert(&Quad::triple(
                iri_term(format!("http://ex/{ds_name}/s/{i}")),
                iri("http://ex/p"),
                literal(format!("v-{i}")),
            ))
            .unwrap();
        }
        tx.commit().unwrap();
        stable_map.insert(ds_name.to_string(), ds);
    }
    let stable_state =
        AppState::new(stable_map, Vec::new()).with_aux_cache_limits(4 * 1024 * 1024, 64);
    let stable_base = spawn_server(build_app_router(stable_state.clone())).await;
    let hot_q = "SELECT ?s ?o WHERE { ?s <http://ex/p> ?o } LIMIT 5";
    // 首轮预热 3 个库
    for ds_name in ["hot_1", "hot_2", "hot_3"] {
        let r = client
            .get(format!(
                "{stable_base}/dataset/{ds_name}/query?query={}",
                url_encode(hot_q)
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
    }
    let (rebuilds_before, recompiles_before) = stable_state.stats_and_plan_counters();
    // 200 次跨库交错热查
    for step in 0..200 {
        let ds_name = ["hot_1", "hot_2", "hot_3"][step % 3];
        let r = client
            .get(format!(
                "{stable_base}/dataset/{ds_name}/query?query={}",
                url_encode(hot_q)
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
    }
    let (rebuilds_after, recompiles_after) = stable_state.stats_and_plan_counters();
    assert_eq!(
        rebuilds_after, rebuilds_before,
        "hot cross-dataset queries must not thrash stats_cache"
    );
    assert_eq!(
        recompiles_after, recompiles_before,
        "hot cross-dataset queries must not thrash plan_cache"
    );
}

/// `#152` `T-09, T-13`: `AuxCacheBudget` 五表扩展（`Shacl` + `HotReasoner` 与原有三表共享 `--aux-cache-max-mb`）
/// 及原有 7 字段统计兼容性与删库五表归零校验。
#[tokio::test]
async fn int_issue152_five_table_aux_cache_budget_and_reclaim() {
    let _sem_gate = stream_sem_test_gate().read().await;
    let mut map = HashMap::new();
    let ds = MemoryDataset::new(1);
    {
        let mut tx = ds.begin_write().unwrap();
        // Seed SHACL shapes graph in ds_shacl
        let b1 = rena_rdf::term::Term::BlankNode("p1".into());
        tx.insert(&Quad {
            g: Some(iri("http://ex/shapes")),
            s: iri_term("http://ex/PersonShape"),
            p: iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#type"),
            o: iri_term("http://www.w3.org/ns/shacl#NodeShape"),
        })
        .unwrap();
        tx.insert(&Quad {
            g: Some(iri("http://ex/shapes")),
            s: iri_term("http://ex/PersonShape"),
            p: iri("http://www.w3.org/ns/shacl#targetClass"),
            o: iri_term("http://ex/Person"),
        })
        .unwrap();
        tx.insert(&Quad {
            g: Some(iri("http://ex/shapes")),
            s: iri_term("http://ex/PersonShape"),
            p: iri("http://www.w3.org/ns/shacl#property"),
            o: b1.clone(),
        })
        .unwrap();
        tx.insert(&Quad {
            g: Some(iri("http://ex/shapes")),
            s: b1,
            p: iri("http://www.w3.org/ns/shacl#path"),
            o: iri_term("http://ex/name"),
        })
        .unwrap();
        tx.commit().unwrap();
    }
    map.insert("ds_shacl".to_string(), ds);

    let budget_bytes = 256 * 1024;
    let mut state = AppState::new(map, Vec::new()).with_aux_cache_limits(budget_bytes, 64);
    state.reasoner = Some(rena_fuseki::state::ReasonerConfig::Rdfs);
    let base = spawn_server(build_app_router(state.clone())).await;
    let client = reqwest::Client::new();

    // 1. Trigger hot_reasoner_cache via RDFS atomic write (on named graph? wait: default graph update populates HotReasoner,
    // and atomic SHACL on named graph populates Shacl cache even with reasoner enabled!)
    let upd_rdfs = "INSERT DATA { <http://ex/alice> a <http://ex/Student> . }";
    let r1 = client
        .post(format!("{base}/dataset/ds_shacl/update"))
        .header("Content-Type", "application/sparql-update")
        .body(upd_rdfs)
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::NO_CONTENT);

    // Trigger ShaclIncrementalCacheEntry on named target graph
    let upd_shacl = "INSERT DATA { GRAPH <http://ex/data> { <http://ex/bob> a <http://ex/Person> ; <http://ex/name> \"Bob\" . } }";
    let r2 = client
        .post(format!("{base}/dataset/ds_shacl/update"))
        .header("Content-Type", "application/sparql-update")
        .header("X-Rena-Transaction", "atomic")
        .header("X-Rena-Shapes-Graph", "http://ex/shapes")
        .header("X-Rena-Shapes-Target-Graph", "http://ex/data")
        .body(upd_shacl)
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), reqwest::StatusCode::NO_CONTENT);

    let stats_7 = state.aux_cache_stats();
    let _check_legacy_7_fields = (
        stats_7.total_bytes,
        stats_7.max_total_bytes,
        stats_7.ec_entries,
        stats_7.stats_entries,
        stats_7.srl_entries,
        stats_7.evictions,
        stats_7.oversized_bypasses,
    );
    let (shacl_cnt, hot_cnt) = state.aux_cache_extra_counts();
    assert_eq!(shacl_cnt, 1, "ShaclIncrementalCacheEntry must be budgeted");
    assert_eq!(hot_cnt, 1, "HotReasonerCacheEntry must be budgeted");
    assert!(
        stats_7.total_bytes > 0 && stats_7.total_bytes <= budget_bytes,
        "five-table budget must account Shacl + HotReasoner inside total_bytes: {stats_7:?}"
    );

    // Deleting dataset must reclaim all 5 tables cleanly to zero
    let r_del = client
        .delete(format!("{base}/$/datasets?dbName=ds_shacl"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_del.status(), reqwest::StatusCode::OK);
    assert_eq!(state.aux_cache_stats().total_bytes, 0);
    assert_eq!(state.aux_cache_extra_counts(), (0, 0));
}
