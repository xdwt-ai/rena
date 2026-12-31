//! W3C SHACL Core 套件门禁（批 F T5；conf_shacl_001~006 + 类别双处同步）

use rena_rdf::term::{NamedNode, Term};
use rena_shacl::report::{ValidationReport, ValidationResult};
use rena_shacl::shape::property_shape::PathExpr;
use rena_shacl::shape::sh;
mod common;

use rena_shacl::w3c;
use std::path::PathBuf;

fn suite_dir() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/conformance/w3c-shacl"
    ))
}

fn exemptions_path() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/conformance/w3c-shacl-exemptions.tsv"
    ))
}

// 覆盖:测试设计§5.2——manifest 解析与分类（core + sparql 全量计分，批 N T4 起）
// 计数校准（T5 首跑实测）：ADR-F2 取证 3「component 4 / 合计 121」把
// sparql/component/nodeValidator-001.ttl 计入——该文件在目录中存在但未被
// component/manifest.ttl mf:include 挂载（上游套件孤立文件），mf:include 递归
// 可达条目 = core 98 + sparql 22 = 120（与详设 §3.3.3「120 条」一致）
#[test]
fn conf_shacl_001_manifest_parse_and_classification() {
    let entries = w3c::load_manifest(&suite_dir()).expect("manifest 解析");
    let counted = entries.iter().filter(|e| e.skipped.is_none()).count();
    let skipped = entries.iter().filter(|e| e.skipped.is_some()).count();
    assert_eq!(
        entries.len(),
        120,
        "core 98 + sparql 22 = 120（mf:include 可达口径；nodeValidator-001.ttl 上游未挂载）"
    );
    // 批 N T4：sparql/ 子树转计分（Debt #14 清偿，SHACL-SPARQL 落地）——
    // 120 全量计分、零 Skipped
    assert_eq!(
        counted, 120,
        "core 98 + sparql 22 全量计分（批 N T4 转计分）"
    );
    assert_eq!(skipped, 0, "Skipped 裁剪摘除");
}

// 覆盖:测试设计§5.2——条目字段完整 + 引用文件存在（<> 与相对路径解析，ADR-F2 取证 2）
#[test]
fn conf_shacl_002_entry_fields_and_files_exist() {
    let entries = w3c::load_manifest(&suite_dir()).expect("manifest 解析");
    for e in &entries {
        assert!(!e.id.is_empty());
        assert!(
            std::path::Path::new(&e.data_graph).exists(),
            "{} data_graph 不存在: {}",
            e.id,
            e.data_graph
        );
        assert!(
            std::path::Path::new(&e.shapes_graph).exists(),
            "{} shapes_graph 不存在: {}",
            e.id,
            e.shapes_graph
        );
    }
    // <> = 条目文件自身 抽检（minCount-001：dataGraph/shapesGraph 均为 <>）
    let mc = entries
        .iter()
        .find(|e| e.id == "core/property#minCount-001")
        .expect("minCount-001 条目存在");
    assert_eq!(mc.data_graph, mc.shapes_graph, "<> 双侧同文");
    assert!(mc.data_graph.ends_with("minCount-001.ttl"));
    assert!(!mc.expected.conforms, "minCount-001 期望 conforms=false");
    assert_eq!(mc.expected.results.len(), 1);
}

// 覆盖:测试设计§5.2——套件版本钉死（VERSION.txt + 40 位全形 SHA）
#[test]
fn conf_shacl_003_version_pinned() {
    let v = std::fs::read_to_string(suite_dir().join("VERSION.txt")).expect("VERSION.txt");
    let sha_line = v
        .lines()
        .find(|l| l.starts_with("commit: "))
        .expect("commit 行");
    let sha = sha_line.trim_start_matches("commit: ");
    assert_eq!(sha.len(), 40, "40 位全形 SHA");
    assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
}

// 覆盖:CI门禁规则§5——豁免台账合法（test_id 命中 + 理由 ≥10 字符 + 类别已知）
#[test]
fn conf_shacl_004_exemptions_valid() {
    let entries = w3c::load_manifest(&suite_dir()).expect("manifest 解析");
    let exemptions = w3c::load_exemptions(&exemptions_path()).expect("台账解析");
    for x in &exemptions {
        assert!(
            entries.iter().any(|e| e.id == x.test_id),
            "豁免 test_id 未命中套件条目: {}",
            x.test_id
        );
        assert!(
            x.reason.chars().count() >= 10,
            "豁免理由 <10 字符: {}",
            x.test_id
        );
        if let Some(cat) = &x.design_cut {
            assert!(
                w3c::DESIGN_CUT_CATEGORIES.contains(&cat.as_str()),
                "未知设计裁剪单类别: {cat}"
            );
        }
    }
}

// 覆盖:测试设计§5.1——SHACL Core 套件 adj ≥90% 且非设计裁剪豁免 ≤5%（ADR-F8；CI 硬门禁）
// 报告产出：docs/ledger/conformance-shacl-core.md（人读）+ target/conformance-shacl.json
// （机读，批 J T6 增补；字段同构 SPARQL conformance-sparql.json）
#[test]
#[ignore = "CI 硬门禁（本地耗时）：cargo test -p rena-shacl --test w3c_shacl_suite -- --ignored"]
fn conf_shacl_005_pass_rate_gate() {
    let entries = w3c::load_manifest(&suite_dir()).expect("manifest 解析");
    let exemptions = w3c::load_exemptions(&exemptions_path()).expect("台账解析");
    // 批 N T4：SPARQL 委托桥注入（sparql/ 子树 22 条计分面；1.1 历史兼容 lint 口径）
    let r = w3c::run_suite(
        &entries,
        &exemptions,
        Some(std::sync::Arc::new(common::ShaclSparqlBridge11)),
    );
    let ledger = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/ledger/conformance-shacl-core.md"
    ));
    w3c::write_report(&r, &ledger).expect("刷新报告");
    let json = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/conformance-shacl.json"
    ));
    w3c::write_report_json(&r, &json).expect("刷新机读报告");
    let counted = (r.total - r.exempted) as f64;
    let adj = if counted > 0.0 {
        r.pass as f64 / counted
    } else {
        1.0
    };
    let non_dc = (r.exempted - r.exempted_design_cut) as f64 / r.total.max(1) as f64;
    assert!(
        adj >= 0.90,
        "adj {adj:.3} < 0.90；失败清单:\n{}",
        r.failures.join("\n")
    );
    assert!(
        non_dc <= 0.05,
        "非设计裁剪豁免占比 {non_dc:.3} > 0.05（OVER-EXEMPT，须回 plan review）"
    );
    // 批 N T4 专项锁（评审 M-3）：sparql/ 子树 22 条 pass+豁免 == 22（防 adj
    // 口径吸收静默失败——sparql 面逐条可见）
    let sparql_pass_plus_exempt = {
        let entries = w3c::load_manifest(&suite_dir()).expect("manifest 解析");
        let sparql_entries: Vec<_> = entries
            .iter()
            .filter(|e| e.suite.starts_with("sparql"))
            .collect();
        assert_eq!(sparql_entries.len(), 22, "sparql 子树 22 条挂载口径");
        let failed_ids: std::collections::HashSet<&str> = r
            .failures
            .iter()
            .filter_map(|f| f.split(" → ").next())
            .collect();
        sparql_entries
            .iter()
            .filter(|e| !failed_ids.contains(e.id.as_str()))
            .count()
    };
    assert_eq!(
        sparql_pass_plus_exempt, 22,
        "sparql 子树 pass+豁免 == 22（失败清单：{:?}）",
        r.failures
    );
}

// 覆盖:ADR-F3——比对器口径（conforms 硬等/字段子集/重复期望宽容/message 保留/resultPath canonical）
#[test]
fn conf_shacl_006_report_comparator() {
    use rena_shacl::shape::Shape;
    let shape = Shape {
        id: Term::NamedNode(NamedNode::new("http://ex.org/S")),
        path: Some(PathExpr::Predicate(NamedNode::new("http://ex.org/p"))),
        targets: vec![],
        constraints: vec![],
        constraint_anns: vec![],
        property_shapes: vec![],
        deactivated: false,
        severity: sh("Violation"),
        messages: vec![],
        values_queries: vec![],
        values_exprs: vec![],
        default_values: vec![],
        conditions: vec![],
        deactivated_queries: vec![],
    };
    let mk = || {
        ValidationResult::for_shape(
            &shape,
            &Term::NamedNode(NamedNode::new("http://ex.org/A")),
            None,
            sh("MinCountConstraintComponent"),
        )
    };
    // conforms 不等 → FAIL
    let actual_bad = ValidationReport {
        conforms: true,
        results: vec![],
        truncated: false,
        has_violation: false,
        warnings: vec![],
    };
    let expected = w3c::ExpectedReport {
        conforms: false,
        results: vec![],
        conformance_disallows: vec![],
    };
    assert!(w3c::compare_report(&actual_bad, &expected).is_err());
    // 期望条目字段子集匹配 + 实际多出条目不判负 + 重复期望条目宽容（非注入）
    let actual = ValidationReport {
        conforms: false,
        results: vec![mk()],
        truncated: false,
        has_violation: true,
        warnings: vec![],
    };
    let er = w3c::ExpectedResult {
        focus_node: Some(Term::NamedNode(NamedNode::new("http://ex.org/A"))),
        result_path: Some("<http://ex.org/p>".into()),
        value: None,
        severity: None, // 未出现字段不约束
        source_shape: None,
        component: Some(sh("MinCountConstraintComponent")),
        source_constraint: None,
        detail: vec![],
        messages: vec![],
    };
    let expected2 = w3c::ExpectedReport {
        conforms: false,
        results: vec![er.clone(), er], // 重复期望条目（class-003/shared.ttl 争议语义宽容）
        conformance_disallows: vec![],
    };
    assert!(w3c::compare_report(&actual, &expected2).is_ok());
    // 期望 focusNode 不符 → FAIL
    let expected3 = w3c::ExpectedReport {
        conforms: false,
        results: vec![w3c::ExpectedResult {
            focus_node: Some(Term::NamedNode(NamedNode::new("http://ex.org/B"))),
            ..er2_placeholder()
        }],
        conformance_disallows: vec![],
    };
    assert!(w3c::compare_report(&actual, &expected3).is_err());
    // resultPath canonical：SEQ 串匹配 Sequence path
    let mut seq_shape = shape.clone();
    seq_shape.path = Some(PathExpr::Sequence(vec![
        PathExpr::Predicate(NamedNode::new("http://ex.org/p")),
        PathExpr::Predicate(NamedNode::new("http://ex.org/q")),
    ]));
    let seq_result = ValidationResult::for_shape(
        &seq_shape,
        &Term::NamedNode(NamedNode::new("http://ex.org/A")),
        None,
        sh("ClassConstraintComponent"),
    );
    let actual_seq = ValidationReport {
        conforms: false,
        results: vec![seq_result],
        truncated: false,
        has_violation: true,
        warnings: vec![],
    };
    let expected_seq = w3c::ExpectedReport {
        conforms: false,
        results: vec![w3c::ExpectedResult {
            focus_node: None,
            result_path: Some("SEQ(<http://ex.org/p>,<http://ex.org/q>)".into()),
            value: None,
            severity: None,
            source_shape: None,
            component: None,
            source_constraint: None,
            detail: vec![],
            messages: vec![],
        }],
        conformance_disallows: vec![],
    };
    assert!(w3c::compare_report(&actual_seq, &expected_seq).is_ok());
}

fn er2_placeholder() -> w3c::ExpectedResult {
    w3c::ExpectedResult {
        focus_node: None,
        result_path: None,
        value: None,
        severity: None,
        source_shape: None,
        component: None,
        source_constraint: None,
        detail: vec![],
        messages: vec![],
    }
}

// 覆盖:CI门禁规则§5——设计裁剪单类别双处同步（批 E T5 机器锁定先例）
#[test]
fn conf_shacl_design_cut_categories_synced_with_ci_rule() {
    let mut const_cats: Vec<String> = w3c::DESIGN_CUT_CATEGORIES
        .iter()
        .map(|s| s.to_string())
        .collect();
    const_cats.sort_unstable();
    assert!(!const_cats.is_empty(), "DESIGN_CUT_CATEGORIES 不应为空");
    let mut deduped = const_cats.clone();
    deduped.dedup();
    assert_eq!(
        const_cats.len(),
        deduped.len(),
        "DESIGN_CUT_CATEGORIES 不应含重复项"
    );

    let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ci_rule_path = workspace_root.join("docs/rules/CI门禁规则.md");
    if !ci_rule_path.exists() && !workspace_root.join(".harness").exists() {
        return;
    }

    // CI门禁规则.md §5 SHACL Core 子表：行以 | 开头且含「shacl-core」，取第一列（类别名）
    let rule = std::fs::read_to_string(&ci_rule_path).expect("read CI门禁规则.md");
    let mut doc_cats: Vec<String> = Vec::new();
    for line in rule.lines() {
        let line = line.trim();
        if line.starts_with('|') && line.contains("shacl-core") {
            if let Some(first) = line.split('|').nth(1) {
                let name = first.trim().trim_matches('`').trim();
                if !name.is_empty() && name != "类别" && !name.starts_with('-') {
                    doc_cats.push(name.to_string());
                }
            }
        }
    }
    doc_cats.sort_unstable();
    doc_cats.dedup();
    assert_eq!(
        const_cats.len(),
        doc_cats.len(),
        "类别计数不一致：常量 {const_cats:?} vs 文档 {doc_cats:?}"
    );
    assert_eq!(
        const_cats, doc_cats,
        "DESIGN_CUT_CATEGORIES 与 CI门禁规则.md §5 SHACL Core 子表不一致（须双处同步）"
    );
}
