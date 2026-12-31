use reqwest::StatusCode;
use rmcp::model::ClientConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use serde_json::{json, Value};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn ensure_no_proxy() {
    std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
    std::env::set_var("no_proxy", "127.0.0.1,localhost");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind loopback")
        .local_addr()
        .unwrap()
        .port()
}

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn client() -> reqwest::Client {
    ensure_no_proxy();
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(15))
        .no_proxy()
        .build()
        .unwrap()
}

async fn spawn_rena() -> (ChildGuard, String) {
    ensure_no_proxy();
    let bin = env!("CARGO_BIN_EXE_rena");
    let port = free_port();
    let child = Command::new(bin)
        .args(["serve", "--port", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn rena");
    let mut guard = ChildGuard(child);
    let base = format!("http://127.0.0.1:{port}");
    let c = client();
    for _ in 0..150 {
        if let Ok(Some(st)) = guard.0.try_wait() {
            panic!("rena exited early: {st}");
        }
        if c.get(format!("{base}/v1/health"))
            .send()
            .await
            .is_ok_and(|r| r.status().as_u16() == 200)
        {
            return (guard, base);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("rena health timeout");
}

const E2E_SCHEMA: &str = r#"
@prefix rmeta: <https://rena.xingdongweitu.com/meta#> .
@prefix owl:   <http://www.w3.org/2002/07/owl#> .
@prefix rdfs:  <http://www.w3.org/2000/01/rdf-schema#> .
@prefix sh:    <http://www.w3.org/ns/shacl#> .
@prefix ex:    <https://example.org/e2e3#> .

ex:Agent rdfs:subClassOf rmeta:Perspective .
ex:coPresence rdfs:subPropertyOf rmeta:coPresence ; rdfs:domain ex:Agent .
ex:loc a owl:FunctionalProperty ; rmeta:perspectival true .
ex:WindowShape a sh:NodeShape ;
    rmeta:validFrom 5 ;
    rmeta:perspectival true ;
    sh:targetClass ex:Unit ;
    sh:property [ sh:path ex:loc ; sh:maxCount 1 ] .
"#;

#[tokio::test]
async fn wave3_http_and_mcp_e2e_collapse_reclassify_reconcile_and_removed_retcon_404() {
    let (_guard, base) = spawn_rena().await;
    let c = client();

    // 1. /mcp tools/list 默认注册 15 工具（启用 legacy-causal 为 21 工具），均含 14 个 LO 工具（已移除 lo_retcon）
    let mcp = ClientConfig::default()
        .serve(StreamableHttpClientTransport::from_uri(format!(
            "{base}/mcp"
        )))
        .await
        .expect("rmcp connect");
    let tools = mcp.list_tools(None).await.expect("list_tools").tools;
    let expected_tools = if cfg!(feature = "legacy-causal") {
        21
    } else {
        15
    };
    assert_eq!(tools.len(), expected_tools);
    assert_eq!(
        tools.iter().filter(|t| t.name.starts_with("lo_")).count(),
        14
    );
    assert!(tools.iter().any(|t| t.name == "lo_ledger"));
    assert!(tools.iter().any(|t| t.name == "lo_epoch_proposal"));
    assert!(tools.iter().all(|t| t.name != "lo_retcon"));

    // 2. 发布 Mode R 纪元
    let put = c
        .put(format!("{base}/v1/api/lo/v1/datasets/default/schema"))
        .json(&json!({ "payload": E2E_SCHEMA, "format": "turtle", "authority_mode": "rena" }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);

    // 3. 写端携带 ablate 必须返回 400 ABLATE_FORBIDDEN_ON_MUTATION；旧 /lo/retcon 返回 404
    let ablate_err = c
        .post(format!("{base}/v1/api/lo/v1/datasets/default/commit"))
        .json(&json!({ "ref": "canonical", "ablate": true, "adds": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(ablate_err.status(), StatusCode::BAD_REQUEST);
    let ablate_body: Value = ablate_err.json().await.unwrap();
    assert_eq!(ablate_body["error"]["code"], "ABLATE_FORBIDDEN_ON_MUTATION");

    let retcon_404 = c
        .post(format!("{base}/v1/api/lo/v1/datasets/default/retcon"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(retcon_404.status(), StatusCode::NOT_FOUND);

    // 4. Mode R 提交：含历史裸冲突 OldUnit、游标 5 冲突 NewUnit、开放槽位与 3 个野生三元组
    let sparql = r#"
PREFIX rdf:   <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
PREFIX rmeta: <https://rena.xingdongweitu.com/meta#>
PREFIX ex:    <https://example.org/e2e3#>
INSERT DATA {
    ex:Witness a ex:Agent .
    ex:OldUnit a ex:Unit ; ex:loc ex:Tower , ex:Gate .
    ex:NewUnit a ex:Unit ; ex:coPresence ex:Witness ; ex:loc ex:Hall , ex:Vault .
    [ rdf:reifies <<( ex:NewUnit ex:loc ex:Vault )>> ; rmeta:cursor 5 ] .
    ex:SlotChoice a rmeta:Open ;
        rmeta:about ex:NewUnit ;
        rmeta:onProperty ex:loc ;
        rmeta:candidate ex:Hall , ex:Port ;
        rmeta:keepOpen 1 .
    ex:N1 ex:wildAttr "a" .
    ex:N2 ex:wildAttr "b" .
    ex:N3 ex:wildAttr "c" .
}
"#;
    let commit_r = c
        .post(format!("{base}/v1/api/lo/v1/datasets/default/commit"))
        .header("if-match", "1")
        .json(&json!({ "ref": "canonical", "sparql_update": sparql }))
        .send()
        .await
        .unwrap();
    assert_eq!(commit_r.status(), StatusCode::OK);
    let commit_json: Value = commit_r.json().await.unwrap();
    let gen_now = commit_json["state_generation"].as_u64().unwrap();

    // 5. /awaken：核对 open_slots、OP3 跳过历史裸三元组并只对 NewUnit 报警、输出 reclassify_hints
    let awk: Value = c
        .post(format!("{base}/v1/api/lo/v1/datasets/default/awaken"))
        .json(&json!({ "cursor": 6, "focus": ["https://example.org/e2e3#NewUnit"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(awk["open_slots"].as_array().unwrap().len(), 1);
    assert!(awk.get("commitments").is_none());
    assert!(
        awk["truncations"]["unscoped_naked_triples_skipped"]
            .as_u64()
            .unwrap()
            >= 1
    );
    let viols = awk["shacl_violations"].as_array().unwrap();
    assert_eq!(viols.len(), 1);
    assert_eq!(
        viols[0]["focus_node"]["value"],
        "https://example.org/e2e3#NewUnit"
    );
    assert_eq!(awk["reclassify_hints"].as_array().unwrap().len(), 1);

    // 6. Mode R POST /commit reclassify_assertions_to_belief 原子重分类
    let old_triple = json!({
        "s": { "kind": "iri", "value": "https://example.org/e2e3#NewUnit" },
        "p": "https://example.org/e2e3#loc",
        "o": { "kind": "iri", "value": "https://example.org/e2e3#Hall" }
    });
    let rd_ok = c
        .post(format!("{base}/v1/api/lo/v1/datasets/default/commit"))
        .header("if-match", gen_now.to_string())
        .json(&json!({
            "ref": "canonical",
            "reclassify_assertions_to_belief": [{
                "retract_triple": old_triple,
                "cursor": 6,
                "belief_holders": ["https://example.org/e2e3#Witness"],
                "valid_from_cursor": 2
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rd_ok.status(), StatusCode::OK);
    let rd_json: Value = rd_ok.json().await.unwrap();
    assert_eq!(rd_json["committed"], true);
    assert_eq!(rd_json["retracted_count"], 1);
    assert_eq!(rd_json["belief_records_added"], 1);

    // 7. 查 /feed 含 schema_growth_candidate 与 assertions_reclassified
    let feed: Value = c
        .get(format!("{base}/v1/api/lo/v1/datasets/default/feed?since=0"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let kinds: Vec<&str> = feed["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["event_kind"].as_str())
        .collect();
    assert!(kinds.contains(&"schema_growth_candidate"));
    assert!(kinds.contains(&"assertions_reclassified"));
}

#[tokio::test]
async fn mode_u_standard_rdf12_reifier_update_expires_historical_belief() {
    use rmcp::model::CallToolRequestParams;

    let (_guard, base) = spawn_rena().await;
    let c = client();

    let ds = "mode_u_reclassify_e2e";
    let cr = c
        .post(format!("{base}/v1/datasets"))
        .json(&json!({ "name": ds }))
        .send()
        .await
        .unwrap();
    assert!(cr.status().is_success());

    let schema_u = r#"
@prefix rmeta: <https://rena.xingdongweitu.com/meta#> .
@prefix rdfs:  <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd:   <http://www.w3.org/2001/XMLSchema#> .
@prefix ex:    <https://example.org/u3#> .

ex:Agent rdfs:subClassOf rmeta:Perspective .
ex:coPresence rdfs:subPropertyOf rmeta:coPresence ; rdfs:domain ex:Agent .
ex:SignalLoc rdfs:subPropertyOf rmeta:signal ; rmeta:salience "0.9"^^xsd:decimal .
ex:RS1 a rmeta:RuleSet ; rmeta:prologue "PREFIX ex: <https://example.org/u3#>\n" .
ex:LocSigRule a rmeta:Rule ;
    rmeta:inRuleSet ex:RS1 ;
    rmeta:validFrom 1 ;
    rmeta:srl "RULE { ?s ex:SignalLoc ?o } WHERE { ?s ex:loc ?o . }" .
"#;
    let put = c
        .put(format!(
            "{base}/v1/api/lo/v1/datasets/{ds}/schema?expected_epoch=0"
        ))
        .json(&json!({
            "payload": schema_u,
            "format": "turtle",
            "authority_mode": "upstream",
            "canonical_graphs": ["urn:tq:canon"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);

    let seed_sql = r#"
PREFIX ex: <https://example.org/u3#>
INSERT DATA {
  GRAPH <urn:tq:canon> {
    ex:Witness a ex:Agent ; ex:coPresence ex:Plaza .
    ex:Unit1 ex:coPresence ex:Plaza ; ex:loc ex:Hall .
  }
}
"#;
    let su1 = c
        .post(format!("{base}/dataset/{ds}/update"))
        .header("content-type", "application/sparql-update; charset=UTF-8")
        .body(seed_sql)
        .send()
        .await
        .unwrap();
    assert!(su1.status().is_success());

    // 标准 W3C SPARQL 1.2 Update 重分类事务（无 /lo/retcon 依赖）
    let reclassify_sql = r#"
PREFIX rdf:   <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
PREFIX rmeta: <https://rena.xingdongweitu.com/meta#>
PREFIX xsd:   <http://www.w3.org/2001/XMLSchema#>
PREFIX ex:    <https://example.org/u3#>
DELETE DATA {
  GRAPH <urn:tq:canon> { ex:Unit1 ex:loc ex:Hall . }
} ;
INSERT DATA {
  GRAPH <urn:tq:canon> {
    _:wt rdf:reifies <<( ex:Unit1 ex:loc ex:Hall )>> ;
         rmeta:worldTruth rmeta:False ;
         rmeta:cursor "6"^^xsd:nonNegativeInteger .
    _:b1 a rmeta:Belief ;
         rdf:reifies <<( ex:Unit1 ex:loc ex:Hall )>> ;
         rmeta:holder ex:Witness ;
         rmeta:truthValue rmeta:True ;
         rmeta:validFrom "1"^^xsd:nonNegativeInteger ;
         rmeta:validUntil "6"^^xsd:nonNegativeInteger .
    _:b2 a rmeta:Belief ;
         rdf:reifies <<( ex:Unit1 ex:loc ex:Hall )>> ;
         rmeta:holder ex:Witness ;
         rmeta:truthValue rmeta:False ;
         rmeta:validFrom "6"^^xsd:nonNegativeInteger .
    ex:Unit1 ex:loc ex:Vault .
  }
}
"#;
    let su2 = c
        .post(format!("{base}/dataset/{ds}/update"))
        .header("content-type", "application/sparql-update; charset=UTF-8")
        .body(reclassify_sql)
        .send()
        .await
        .unwrap();
    assert!(su2.status().is_success());

    let awk10: Value = c
        .post(format!("{base}/v1/api/lo/v1/datasets/{ds}/awaken"))
        .json(&json!({
            "focus": ["https://example.org/u3#Unit1"],
            "perspectives": ["https://example.org/u3#Witness"],
            "caller_scope_actor": "https://example.org/u3#Witness",
            "cursor": 10
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let beliefs10 = awk10["epistemic_views"][0]["beliefs"].as_array().unwrap();
    let hall_b10 = beliefs10
        .iter()
        .find(|b| b["triple"]["o"]["value"] == "https://example.org/u3#Hall")
        .unwrap();
    assert_eq!(hall_b10["truth_value"], "F");
    let sig_blob10 = serde_json::to_string(&awk10["signal_facets"]).unwrap();
    assert!(!sig_blob10.contains("Hall"));
    assert!(sig_blob10.contains("Vault"));

    let awk4: Value = c
        .post(format!("{base}/v1/api/lo/v1/datasets/{ds}/awaken"))
        .json(&json!({
            "focus": ["https://example.org/u3#Unit1"],
            "perspectives": ["https://example.org/u3#Witness"],
            "caller_scope_actor": "https://example.org/u3#Witness",
            "cursor": 4
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let beliefs4 = awk4["epistemic_views"][0]["beliefs"].as_array().unwrap();
    let hall_b4 = beliefs4
        .iter()
        .find(|b| b["triple"]["o"]["value"] == "https://example.org/u3#Hall")
        .unwrap();
    assert_eq!(hall_b4["truth_value"], "T");

    let mcp = ClientConfig::default()
        .serve(StreamableHttpClientTransport::from_uri(format!(
            "{base}/mcp"
        )))
        .await
        .expect("rmcp connect");
    let call_res = mcp
        .call_tool(
            CallToolRequestParams::new("lo_verify").with_arguments(
                json!({
                    "dataset": ds,
                    "action": "pass2_refutation",
                    "spans": [],
                    "request": {
                        "claim_id": "cl_mcp_empty",
                        "auth": { "caller_id": "u", "allowed_scopes": ["public"], "max_cursor": 5 },
                        "disjunctive_paths": [{ "path_id": "p1", "target_entities": ["k1"] }],
                        "budget": { "max_extra_spans": 32, "min_non_key_quota": 8, "max_recursion_depth": 2 },
                        "coverage_axes": {
                            "in_slice": true,
                            "authorized_sources_traversed": true,
                            "index_coverage_complete": true,
                            "entity_resolution_confirmed": true,
                            "closure_credential_present": true
                        }
                    }
                })
                .as_object()
                .unwrap()
                .clone(),
            ),
        )
        .await
        .expect("mcp lo_verify call_tool");
    assert_eq!(call_res.is_error, Some(false));
    let txt = call_res
        .content
        .first()
        .and_then(|c| c.as_text())
        .unwrap()
        .text
        .as_str();
    let v_json: Value = serde_json::from_str(txt).unwrap();
    assert_ne!(v_json["receipt"]["verdict"]["status"], "CERTIFIED_IN_K");
}
