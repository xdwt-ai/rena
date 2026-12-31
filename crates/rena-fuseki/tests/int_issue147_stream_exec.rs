//! Issue #147 + #20 (`RENA-DATASET-I147-01`): Fuseki HTTP SELECT 端到端延迟物化流式直出集成测试。
//!
//! 覆盖：
//! 1. 全 7 出口（Pretty/Compact/Vnd JSON、XML、CSV、TSV、RSRB v1）在 <=1024 B 与 >1024 B + zstd 下的端到端一致性（含冷/热编译计划与 `?version=` 钉扎读）；
//! 2. `#20` 无阻断大结果集（12 × 180 KiB ≈ 2.16 MiB > 1 MiB 池）O(1) 流式直出 200 OK 且池使用归零；
//! 3. 客户端中途断连（TCP 读首包后立即断开）触发 `CancelOnDrop` / `MpscByteStream::drop` 取消并在 3s 内回收流许可与内存池；
//! 4. 1024 B 探针期报错前置返 4xx/500/503，绝不先发 HTTP 200；
//! 5. `Accept: ...; version=1.1` 遇末行 RDF 1.2 三元组词项仍精准拒答 406；
//! 6. `HEAD` 大流返回 200 空体且不占编码许可。

use rena_fuseki::routes::router as build_app_router;
use rena_fuseki::state::AppState;
use rena_fuseki::stream_encode_available_permits;
use rena_rdf::term::{BaseDir, Literal, NamedNode, Quad, Term};
use rena_rdf::triple_term::TripleTerm;
use rena_sparql::results_bin::{decode_bin, RsrbDecoded};
use rena_storage::{Dataset, DiskDataset, WriteTx};
use reqwest::header;
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;

fn sem_gate() -> &'static RwLock<()> {
    static GATE: OnceLock<RwLock<()>> = OnceLock::new();
    GATE.get_or_init(|| RwLock::new(()))
}

fn expected_stream_permit_cap() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() * 4).max(32))
        .unwrap_or(32)
}

fn iri(s: &str) -> NamedNode {
    NamedNode::new(s.to_string())
}

fn iri_term(s: &str) -> Term {
    Term::NamedNode(iri(s))
}

fn lit(s: &str) -> Term {
    Term::Literal(Literal {
        lexical: s.to_string(),
        datatype: None,
        lang: None,
        dir: None,
    })
}

fn url_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 3);
    for &b in raw.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn decode_zstd(bytes: &[u8]) -> Vec<u8> {
    zstd::stream::decode_all(std::io::Cursor::new(bytes)).expect("valid zstd payload")
}

async fn spawn_server(app: axum::Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

async fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut pred: F) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if pred() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    pred()
}

fn build_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn seed_disk_dataset(
    small_count: usize,
    large_count: usize,
    blob_count: usize,
) -> (TempDir, DiskDataset) {
    let dir = tempfile::tempdir().unwrap();
    let ds = DiskDataset::open(dir.path(), 1).unwrap();
    {
        let mut tx = ds.begin_write().unwrap();
        for i in 0..small_count {
            tx.insert(&Quad::triple(
                iri_term(&format!("http://ex/small/{i:04}")),
                iri("http://ex/smallProp"),
                lit(&format!("s-{i:04}")),
            ))
            .unwrap();
        }
        let pad = "V".repeat(160);
        for i in 0..large_count {
            tx.insert(&Quad::triple(
                iri_term(&format!("http://ex/large/{i:05}")),
                iri("http://ex/largeProp"),
                lit(&format!("val-{i:05}-{pad}")),
            ))
            .unwrap();
        }
        if blob_count > 0 {
            let huge = "B".repeat(48 * 1024);
            for i in 0..blob_count {
                tx.insert(&Quad::triple(
                    iri_term(&format!("http://ex/blob/{i:04}")),
                    iri("http://ex/blob"),
                    lit(&format!("blob-{i:04}-{huge}")),
                ))
                .unwrap();
            }
        }
        tx.commit().unwrap();
    }
    (dir, ds)
}

#[tokio::test]
async fn int_issue147_seven_formats_small_and_large_zstd_parity() {
    let _g = sem_gate().read().await;
    let (_dir, ds) = seed_disk_dataset(3, 180, 0);
    let ticket = ds.pin_snapshot().unwrap();
    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    let state = AppState::new(map, Vec::new());
    let base = spawn_server(build_app_router(state)).await;
    let client = build_client();

    let small_q = "SELECT ?s ?o WHERE { ?s <http://ex/smallProp> ?o } ORDER BY ?s";
    let large_q = "SELECT ?s ?o WHERE { ?s <http://ex/largeProp> ?o } ORDER BY ?s";

    let accepts = [
        ("pretty", "application/sparql-results+json"),
        ("compact", "application/sparql-results+json; format=compact"),
        ("vnd", "application/vnd.rena.sparql-results+json"),
        ("xml", "application/sparql-results+xml"),
        ("csv", "text/csv"),
        ("tsv", "text/tab-separated-values"),
        ("rsrb", "application/vnd.rena.sparql-results+bin"),
    ];

    // 小结果（<= 1024 B）：精确 Content-Length、全 7 格式两轮命中（覆盖未缓存/热编译计划）
    for (tag, acc) in accepts {
        for round in 0..2 {
            let url = format!("{base}/dataset/default/query?query={}", url_encode(small_q));
            let resp = client
                .get(&url)
                .header(header::ACCEPT, acc)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200, "small {tag} round {round}");
            assert!(
                resp.headers().get(header::CONTENT_LENGTH).is_some(),
                "small <=1024B payload should carry exact Content-Length for {tag}"
            );
            let bytes = resp.bytes().await.unwrap().to_vec();
            match tag {
                "pretty" | "compact" | "vnd" => {
                    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    let bindings = v["results"]["bindings"].as_array().unwrap();
                    assert_eq!(bindings.len(), 3, "{tag}");
                    assert_eq!(bindings[0]["o"]["value"], "s-0000");
                    assert_eq!(bindings[2]["o"]["value"], "s-0002");
                }
                "xml" => {
                    let s = String::from_utf8(bytes).unwrap();
                    assert_eq!(s.matches("<result>").count(), 3);
                    assert!(s.contains("s-0000") && s.contains("s-0002"));
                }
                "csv" => {
                    let s = String::from_utf8(bytes).unwrap();
                    assert_eq!(s.lines().count(), 4);
                }
                "tsv" => {
                    let s = String::from_utf8(bytes).unwrap();
                    assert_eq!(s.lines().count(), 4);
                }
                "rsrb" => match decode_bin(&bytes).unwrap() {
                    RsrbDecoded::Select { vars, rows } => {
                        assert_eq!(vars, vec!["s", "o"]);
                        assert_eq!(rows.len(), 3);
                    }
                    other => panic!("unexpected RSRB variant: {other:?}"),
                },
                _ => unreachable!(),
            }
        }
    }

    // 大结果（> 1024 B）+ Accept-Encoding: zstd：全 7 格式流式一致
    for (tag, acc) in accepts {
        let url = format!("{base}/dataset/default/query?query={}", url_encode(large_q));
        let resp = client
            .get(&url)
            .header(header::ACCEPT, acc)
            .header(header::ACCEPT_ENCODING, "zstd")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "large {tag}");
        assert_eq!(
            resp.headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("zstd"),
            "large {tag} must stream zstd"
        );
        let raw = decode_zstd(&resp.bytes().await.unwrap());
        match tag {
            "pretty" | "compact" | "vnd" => {
                let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
                let bindings = v["results"]["bindings"].as_array().unwrap();
                assert_eq!(bindings.len(), 180, "{tag}");
                assert_eq!(bindings[0]["s"]["value"], "http://ex/large/00000");
                assert_eq!(bindings[179]["s"]["value"], "http://ex/large/00179");
            }
            "xml" => {
                let s = String::from_utf8(raw).unwrap();
                assert_eq!(s.matches("<result>").count(), 180);
            }
            "csv" | "tsv" => {
                let s = String::from_utf8(raw).unwrap();
                assert_eq!(s.lines().count(), 181);
            }
            "rsrb" => match decode_bin(&raw).unwrap() {
                RsrbDecoded::Select { vars, rows } => {
                    assert_eq!(vars, vec!["s", "o"]);
                    assert_eq!(rows.len(), 180);
                }
                other => panic!("unexpected RSRB variant: {other:?}"),
            },
            _ => unreachable!(),
        }
    }

    // `?version=<ticket_id>` 钉扎快照流式路径同享一致性
    let pinned_url = format!(
        "{base}/dataset/default/query?version={}&query={}",
        ticket.id,
        url_encode(large_q)
    );
    let r_pinned = client
        .get(&pinned_url)
        .header(header::ACCEPT, "application/vnd.rena.sparql-results+bin")
        .send()
        .await
        .unwrap();
    assert_eq!(r_pinned.status(), 200);
    match decode_bin(&r_pinned.bytes().await.unwrap()).unwrap() {
        RsrbDecoded::Select { rows, .. } => assert_eq!(rows.len(), 180),
        other => panic!("unexpected RSRB variant for pinned query: {other:?}"),
    }
}

#[tokio::test]
async fn int_issue147_unblocking_stream_succeeds_under_1mib_pool() {
    let _g = sem_gate().read().await;
    // 45 行 × 48 KiB ≈ 2.16 MiB > 1 MiB 池：旧物化 Vec<Bindings> 路径必返 503，
    // `#147+#20` 真流式单行驻留 < 1 MiB 必须 200 OK 且 45 行完整可读、池使用归零。
    let (_dir, ds) = seed_disk_dataset(0, 0, 45);
    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    let state = AppState::new(map, Vec::new()).with_global_query_memory_bytes(1024 * 1024);
    let pool = std::sync::Arc::clone(state.global_query_memory_pool());
    let base = spawn_server(build_app_router(state)).await;
    let client = build_client();

    let q = "SELECT ?s ?o WHERE { ?s <http://ex/blob> ?o }";
    let resp = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(q)
        ))
        .header(header::ACCEPT, "application/sparql-results+json")
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::OK,
        "O(1) streaming SELECT of 45x48KiB rows must not OOM 1 MiB pool"
    );
    let body: serde_json::Value = resp.json().await.unwrap();
    let rows = body["results"]["bindings"].as_array().unwrap();
    assert_eq!(rows.len(), 45);
    let subjects: BTreeSet<String> = rows
        .iter()
        .map(|r| r["s"]["value"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(subjects.len(), 45);
    assert!(
        wait_until(Duration::from_secs(2), || pool.used_bytes() == 0).await,
        "memory pool leaked after streaming SELECT: used={}",
        pool.used_bytes()
    );
}

#[tokio::test]
async fn int_issue147_mid_stream_disconnect_releases_permits_and_pool() {
    let _g = sem_gate().write().await;
    let permits_before = expected_stream_permit_cap();
    assert!(
        wait_until(Duration::from_secs(2), || {
            stream_encode_available_permits() == permits_before
        })
        .await,
        "stream permits did not settle to {permits_before} before test (got {})",
        stream_encode_available_permits()
    );
    // 2500 行 × ~220 B > 550 KiB（远超 1024 B 探针与 256 KiB 通道缓冲）
    let (_dir, ds) = seed_disk_dataset(0, 2500, 0);
    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    let state = AppState::new(map, Vec::new()).with_global_query_memory_bytes(4 * 1024 * 1024);
    let pool = std::sync::Arc::clone(state.global_query_memory_pool());
    let base = spawn_server(build_app_router(state)).await;
    let host = base.strip_prefix("http://").unwrap();

    {
        let mut s = TcpStream::connect(host).await.unwrap();
        let req = format!(
            "GET /dataset/default/query?query={} HTTP/1.1\r\nHost: {host}\r\nAccept: application/sparql-results+json\r\nAccept-Encoding: zstd\r\nConnection: close\r\n\r\n",
            url_encode("SELECT ?s ?o WHERE { ?s <http://ex/largeProp> ?o }")
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut tiny = [0u8; 64];
        let n = s.read(&mut tiny).await.unwrap();
        assert!(n > 0, "expected HTTP response prefix before disconnect");
        // 立刻关闭 TCP 套接字，模拟中途断连
    }

    assert!(
        wait_until(Duration::from_secs(3), || {
            stream_encode_available_permits() == permits_before && pool.used_bytes() == 0
        })
        .await,
        "disconnect did not release permit ({}/{permits_before}) or pool ({})",
        stream_encode_available_permits(),
        pool.used_bytes()
    );
}

#[tokio::test]
async fn int_issue147_probe_errors_head_and_version11_rdf12_parity() {
    let _g = sem_gate().write().await;
    let (_dir, ds) = seed_disk_dataset(0, 120, 20);
    {
        // 末行放 RDF 1.2 三元组词项以测 Accept: ...; version=1.1 回退 406 拒答
        let mut tx = ds.begin_write().unwrap();
        let tt = TripleTerm::new(
            iri_term("http://ex/a"),
            iri("http://ex/b"),
            Term::Literal(Literal {
                lexical: "hi".into(),
                datatype: None,
                lang: Some("en".into()),
                dir: Some(BaseDir::Ltr),
            }),
        );
        tx.insert(&Quad::triple(
            iri_term("http://ex/rdf12/s"),
            iri("http://ex/rdf12Prop"),
            Term::Triple(std::sync::Arc::new(tt)),
        ))
        .unwrap();
        tx.commit().unwrap();
    }

    let mut map = HashMap::new();
    map.insert("default".to_string(), ds);
    // 512 KiB 全局池：ORDER BY ?o 需物化排序 20×48 KiB=960 KiB，必须在探针期返 503
    let state = AppState::new(map, Vec::new()).with_global_query_memory_bytes(512 * 1024);
    let pool = std::sync::Arc::clone(state.global_query_memory_pool());
    let base = spawn_server(build_app_router(state)).await;
    let client = build_client();

    // 1. 阻塞 ORDER BY 超池 → 探针期发头前返 503 + Retry-After: 1
    let oom_q = "SELECT ?s ?o WHERE { ?s <http://ex/blob> ?o } ORDER BY ?o";
    let r_oom = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(oom_q)
        ))
        .header(header::ACCEPT, "application/sparql-results+json")
        .send()
        .await
        .unwrap();
    assert_eq!(r_oom.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        r_oom
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );

    // 2. 非 SILENT 无执行器 SERVICE → 探针期发头前返 500
    let svc_q =
        "SELECT ?x WHERE { SERVICE <http://remote.invalid/sparql> { ?x <http://ex/p> ?y } }";
    let r_svc = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(svc_q)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(r_svc.status(), reqwest::StatusCode::INTERNAL_SERVER_ERROR);

    // 3. Accept: application/sparql-results+json; version=1.1 遇 RDF 1.2 → 406
    let rdf12_q = "SELECT ?s ?o WHERE { ?s <http://ex/rdf12Prop> ?o }";
    let r_11 = client
        .get(format!(
            "{base}/dataset/default/query?query={}",
            url_encode(rdf12_q)
        ))
        .header(
            header::ACCEPT,
            "application/sparql-results+json; version=1.1",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r_11.status(), reqwest::StatusCode::NOT_ACCEPTABLE);

    // 4. HEAD 大结果流：200 OK、空体、不设 Content-Length: 0、许可无泄漏
    let permits_before = expected_stream_permit_cap();
    assert!(
        wait_until(Duration::from_secs(2), || {
            stream_encode_available_permits() == permits_before
        })
        .await,
        "stream permits did not settle to {permits_before} before HEAD check (got {})",
        stream_encode_available_permits()
    );
    let r_head = client
        .head(format!(
            "{base}/dataset/default/query?query={}",
            url_encode("SELECT ?s ?o WHERE { ?s <http://ex/largeProp> ?o }")
        ))
        .header(header::ACCEPT, "application/sparql-results+json")
        .send()
        .await
        .unwrap();
    assert_eq!(r_head.status(), 200);
    assert!(r_head.headers().get(header::CONTENT_LENGTH).is_none());
    assert!(r_head.bytes().await.unwrap().is_empty());
    assert_eq!(stream_encode_available_permits(), permits_before);
    assert!(wait_until(Duration::from_secs(2), || pool.used_bytes() == 0).await);
}
