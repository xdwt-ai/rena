//! 钉版本 W3C SPARQL 1.1 套件 runner（批 D T9 / 决策 D10 / CI门禁规则.md §4-§5）
//!
//! 报告产出：`docs/ledger/conformance-sparql-1.1.md`（人读）+ `target/conformance-sparql.json`（机读）。
//! 门禁 = raw 通过率 ≥ 90%（ADR-J4，批 J T6 实测后定死）**且** 调整后通过率（扣豁免）≥ 95%
//! **且** 非设计裁剪单类别豁免占比 ≤ 5%（设计裁剪单类别豁免允许超 5%，见 §5 单类别清单）；
//! any_red → panic 阻断 CI。
//!
//! 范围：manifest-all.ttl 全量加载，Update/Protocol/CSV/entailment 类按 v1 范围裁剪跳过
//! （记 skipped 不进分母）；conf005 为 CI 硬门禁（`--ignored` 触发），本地不跑避免耗时。

use rena_sparql::w3c;
use std::path::PathBuf;

fn suite_dir() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/conformance/w3c-sparql11")
        .canonicalize()
        .expect("tests/conformance/w3c-sparql11 目录须存在（跑 scripts/vendor-sparql-tests.mjs）")
}

fn exemptions_path() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/conformance/sparql11-exemptions.tsv")
}

fn workspace_root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

// 覆盖:批 E C1 前置（isomorphic 升级 quad 级：canonical/rename 前置 g 分量；
// 回归断言——两侧 g 全 None（既有 CONSTRUCT 三元组比对场景）行为不变；图名敏感判定生效）
#[test]
fn conf_isomorphic_quad_level_graph_sensitive() {
    use rena_rdf::term::{NamedNode, Quad, Term};
    let nn = |s: &str| NamedNode::new(s.to_string());
    let t = |s: &str| Term::NamedNode(nn(s));
    let quad = |g: Option<NamedNode>| Quad {
        g,
        s: t("http://e/s"),
        p: nn("http://e/p"),
        o: t("http://e/o"),
    };
    // 回归①：两侧 g 全 None 且内容相同 → 同构（与改造前行为一致）
    assert!(w3c::isomorphic(&[quad(None)], &[quad(None)]));
    // 回归②：两侧 g 全 None 且内容相异 → 非同构（与改造前行为一致）
    let other = Quad {
        g: None,
        s: t("http://e/s"),
        p: nn("http://e/p"),
        o: t("http://e/x"),
    };
    assert!(!w3c::isomorphic(&[quad(None)], &[other]));
    // 图名敏感：同三元组落默认图 vs 命名图 → 非同构（改造前图盲会误判同构）
    assert!(!w3c::isomorphic(
        &[quad(None)],
        &[quad(Some(nn("http://e/g")))]
    ));
    // bnode 回溯在 quad 级仍生效：标签异、结构同 → 同构
    let ba = Quad {
        g: None,
        s: Term::BlankNode("a".into()),
        p: nn("http://e/p"),
        o: t("http://e/o"),
    };
    let bb = Quad {
        g: None,
        s: Term::BlankNode("b".into()),
        p: nn("http://e/p"),
        o: t("http://e/o"),
    };
    assert!(w3c::isomorphic(&[ba], &[bb]));
}

// 覆盖:测试设计§2.8 CONF-001（manifest-all.ttl 解析：mf:include 递归 + entries 展开）
#[test]
fn conf001_sparql_manifest_parse() {
    let m = w3c::load_manifest(&suite_dir().join("manifest-all.ttl")).unwrap();
    assert!(!m.entries.is_empty(), "sparql11 manifest 须有 entries");
    // 计分类 entry 数据齐备性（批 E I3 适配，按类型分流）：
    // 非 Skipped 且非 Update 类 → query 非空；UpdateEval → update spec 存在且 request 非空；
    // ±UpdateSyntax → query（.ru 文件路径，mf:action 直挂文件）非空
    assert!(
        m.entries
            .iter()
            .filter(|e| !matches!(e.kind, w3c::TestKind::Skipped(_)))
            .all(|e| match e.kind {
                w3c::TestKind::UpdateEval =>
                    e.update.as_ref().is_some_and(|u| !u.request.is_empty()),
                _ => !e.query.is_empty(),
            }),
        "计分类 entry 数据齐备：查询类/±UpdateSyntax 须 query 非空；UpdateEval 须 update spec 非空"
    );
    // 多个套件目录被递归展开（manifest-all.ttl include 30+ 子 manifest）
    let suites: std::collections::HashSet<_> = m.entries.iter().map(|e| e.suite.clone()).collect();
    assert!(
        suites.len() >= 10,
        "须递归展开 ≥10 个子套件，实际 {}",
        suites.len()
    );
}

// 覆盖:测试设计§2.8 CONF-002（测试类型分类：查询类 + 批 E Update 类）
#[test]
fn conf002_sparql_test_type_classification() {
    let m = w3c::load_manifest(&suite_dir().join("manifest-all.ttl")).unwrap();
    assert!(
        m.entries
            .iter()
            .any(|e| e.kind == w3c::TestKind::PositiveSyntax),
        "须含 PositiveSyntax"
    );
    assert!(
        m.entries
            .iter()
            .any(|e| e.kind == w3c::TestKind::NegativeSyntax),
        "须含 NegativeSyntax"
    );
    assert!(
        m.entries.iter().any(|e| e.kind == w3c::TestKind::Eval),
        "须含 Eval"
    );
    // 批 E：Update 类接入计分（149 条现状 Skipped 消减，ADR-E7）
    assert!(
        m.entries
            .iter()
            .any(|e| e.kind == w3c::TestKind::UpdateEval),
        "须含 UpdateEval（批 E 接入）"
    );
    assert!(
        m.entries
            .iter()
            .any(|e| e.kind == w3c::TestKind::PositiveUpdateSyntax),
        "须含 PositiveUpdateSyntax"
    );
    assert!(
        m.entries
            .iter()
            .any(|e| e.kind == w3c::TestKind::NegativeUpdateSyntax),
        "须含 NegativeUpdateSyntax"
    );
    // Protocol/CSV/entailment(非 simple) 仍范围外 Skipped（不计入通过率分母）
    assert!(
        m.entries
            .iter()
            .any(|e| matches!(e.kind, w3c::TestKind::Skipped(_))),
        "须含 Skipped（Protocol/CSV/entailment 等 v1 范围外）"
    );
}

// 覆盖:测试设计§2.8 CONF-003（VERSION.txt 存在且含 commit SHA——防手改 vendored 文件）
#[test]
fn conf003_sparql_version_pinned() {
    let v = std::fs::read_to_string(suite_dir().join("VERSION.txt")).unwrap();
    assert!(v.contains("commit:"), "VERSION.txt 必须记录钉死 commit");
    assert!(
        v.matches(|c: char| c.is_ascii_hexdigit()).count() >= 40,
        "VERSION.txt 须含完整 40 位 SHA"
    );
}

// 覆盖:测试设计§2.8 CONF-004（豁免台账：三列齐全、理由 ≥10 字符、test_id 须命中 manifest）
#[test]
fn conf004_sparql_exemptions_valid() {
    let exempts = w3c::load_exemptions(&exemptions_path()).unwrap();
    for e in &exempts {
        assert!(
            !e.test_id.is_empty() && !e.category.is_empty() && e.reason.len() >= 10,
            "豁免必须三列齐全且理由 ≥10 字符: {e:?}"
        );
    }
    // 豁免 test_id 须命中 manifest（防手误/陈旧豁免静默失效）
    let m = w3c::load_manifest(&suite_dir().join("manifest-all.ttl")).unwrap();
    let ids: std::collections::HashSet<_> = m.entries.iter().map(|e| e.id.clone()).collect();
    for e in &exempts {
        assert!(
            ids.contains(&e.test_id),
            "豁免 test_id 未命中 manifest: {}",
            e.test_id
        );
    }
}

// 覆盖:批 D 出口标准（W3C SPARQL 1.1 套件 ≥95%）/ CI门禁规则.md §4
// 门禁：raw 通过率 ≥ 90%（ADR-J4 实测后定死——当前 95.8%，90% 留 5.8 点余量防边界浮动）
//       且 调整后通过率 adj = pass / (total - exempted) ≥ 95%
//       且 非设计裁剪单类别豁免占比 ≤ 5%（设计裁剪单类别豁免允许超 5%，§5）
// 报告产出 docs/ledger/conformance-sparql-1.1.md + target/conformance-sparql.json
// 深审 I-1（批 J 终审）：门禁判定经 w3c::compute_gate 纯函数（单源），边界单测
// 见 conf005_gate_compute_mutation_lock（非 --ignored，常规 CI 跑）——
// 门禁删除/阈值放宽变异无法存活。
//
// 硬门禁：本地标 #[ignore] 避免每次 cargo test 耗时；CI 跑 `--ignored` = 硬门禁
// （ci.yml conformance job 复用批 C 的 cargo test --workspace -- --ignored，无需改 CI）。
#[test]
#[ignore = "CI 硬门禁：CI 跑 --ignored 触发，any_red panic 阻断；本地跑避免耗时"]
fn conf005_sparql_pass_rate_gate() {
    // ADR-J4 raw 停线阈值（实测后定死）：批 J T1~T5 清 89 条豁免后 raw 实测 95.8%，
    // 90% 留 5.8 点余量防边界浮动（豁免清理/套件升级扰动 ±3 点内不触线）
    const RAW_GATE_PCT: f64 = 90.0;
    let m = w3c::load_manifest(&suite_dir().join("manifest-all.ttl")).unwrap();
    let exemptions = w3c::load_exemptions(&exemptions_path()).unwrap();
    let r = w3c::run_manifest(&m, &exemptions);

    let raw = r.pass as f64 / r.total.max(1) as f64 * 100.0;
    let adj_denominator = r.total - r.exempted;
    let adj = r.pass as f64 / adj_denominator.max(1) as f64 * 100.0;
    let non_design_cut = r.exempted - r.exempted_design_cut;
    let non_design_cut_pct = non_design_cut as f64 / r.total.max(1) as f64 * 100.0;
    // 深审 I-1：门禁判定单源（compute_gate 纯函数；报告/panic/JSON 全由此派生）
    let gate = w3c::compute_gate(raw, adj, non_design_cut_pct);
    let ok = gate.is_pass();
    let raw_ok = raw >= RAW_GATE_PCT;
    let over_exempt = matches!(gate, w3c::Gate::OverExempt);

    // 按套件聚合（报告分套件明细 + 总计门禁）
    let mut per_suite: std::collections::BTreeMap<String, (usize, usize)> =
        std::collections::BTreeMap::new();
    for e in &m.entries {
        if matches!(e.kind, w3c::TestKind::Skipped(_)) {
            continue;
        }
        per_suite.entry(e.suite.clone()).or_default().0 += 1;
    }

    let mut report = String::new();
    report.push_str("# W3C SPARQL 1.1 conformance 报告（批 D T9 / 决策 D2 vendoring）\n\n");
    report.push_str(
        "vendoring 形态：git fetch --depth 1 钉 commit 拷贝（w3c/rdf-tests sparql/sparql11/）。\n",
    );
    report.push_str(
        "范围：manifest-all.ttl 全量加载；Protocol/CSV/entailment(非 simple) 按 v1 范围\n",
    );
    report
        .push_str("裁剪跳过（记 skipped 不进分母）；Update 套件（批 E）接入计分。SELECT 结果为\n");
    report.push_str("绑定多重集比较（v1 不校验\n");
    report.push_str("ORDER BY 顺序）；CONSTRUCT/DESCRIBE 走图同构（bnode 回溯 ≤10）。\n\n");
    report.push_str("| 指标 | 值 |\n|---|---|\n");
    report.push_str(&format!("| total（计分） | {} |\n", r.total));
    report.push_str(&format!("| pass | {} |\n", r.pass));
    report.push_str(&format!("| fail | {} |\n", r.fail));
    report.push_str(&format!(
        "| 豁免（单类别） | {}({}) |\n",
        r.exempted, r.exempted_design_cut
    ));
    report.push_str(&format!("| raw% | {raw:.1} |\n"));
    report.push_str(&format!(
        "| raw 门禁（≥{RAW_GATE_PCT:.0}） | {} |\n",
        if raw_ok { "PASS" } else { "FAIL" }
    ));
    report.push_str(&format!("| 调整后% | {adj:.1} |\n"));
    report.push_str(&format!(
        "| 非设计裁剪豁免占比 | {non_design_cut_pct:.1}% |\n"
    ));
    report.push_str(&format!(
        "| 门禁 | {} |\n\n",
        if ok {
            "PASS"
        } else if over_exempt {
            "OVER-EXEMPT(>5%)"
        } else if !raw_ok {
            "FAIL(RAW<90%)"
        } else {
            "FAIL"
        }
    ));
    report.push_str("## 范围裁剪跳过（skipped，不进分母）\n\n");
    for (reason, n) in &r.skipped {
        report.push_str(&format!("- {reason}: {n} 条\n"));
    }
    report.push_str("\n## 豁免分类明细\n\n| 类别 | 条数 |\n|---|---|\n");
    let mut by_cat: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for e in &exemptions {
        let key = e
            .design_cut
            .clone()
            .unwrap_or_else(|| format!("{}（非单类别）", e.category));
        *by_cat.entry(key).or_default() += 1;
    }
    for (cat, n) in &by_cat {
        report.push_str(&format!("| {cat} | {n} |\n"));
    }
    report.push_str("\n## 失败清单\n\n");
    for f in &r.failures {
        report.push_str(&format!("- FAIL {f}\n"));
    }
    report.push_str("\n## 豁免台账\n\n见 `tests/conformance/sparql11-exemptions.tsv`。\n");
    report.push_str("\n## 已知限制（v1 设计裁剪登记，不伪造通过）\n\n");
    report.push_str(
        "- 内置函数库（批 J T1）：SPARQL 1.1 §17.4 全集 + cast 6 已实现（ADR-J1/J2/J3），\n",
    );
    report
        .push_str("  残余豁免：iri01 相对 IRI 需查询 BASE 解析（数据文档基址解析族）、plus-1/2-\n");
    report.push_str(
        "  corrected 与 bnode01/02 为结果集 bnode 标签直比偏差（bnode 结果标签比较族）。\n",
    );
    report
        .push_str("- EXISTS/NOT EXISTS（批 J T2）：外层绑定经捕获避免 substitute 代入 + 活动图\n");
    report.push_str("  传播（exists03/graph-minus 转绿；EXISTS 内 GRAPH ?g 逐图求值）。残余分歧\n");
    report.push_str(
        "  登记：词法遮蔽模型 vs §18.6 字面 substitute 整体语义（Debt #49）、EXISTS 内\n",
    );
    report.push_str("  SELECT 子查询递归代入（Debt #50）、MINUS 图变量同名过度排除（Debt #51，\n");
    report.push_str("  根治方向 = 图变量绑定移至 GRAPH 算子输出边界）。\n");
    report.push_str("- NegatedPropertySet（批 J T3）：`!a`/`!^a`/`!(...)` 全集按 SPARQL §18.5.1\n");
    report.push_str("  求值（property-path#nps_*/pp10 五条转绿）。\n");
    report.push_str("- SELECT 结果多重集比较不校验 ORDER BY 顺序（顺序敏感比对留 v2）。\n");
    report.push_str("- BIND/子查询变量静态作用域校验（批 J T4）：SPARQL 1.1 §18.2.1\n");
    report.push_str("  (expr AS v) 目标在域约束全量落地（BINDscope6/7/8 + SELECTscope2 转绿）。\n");
    report.push_str("- Update（批 E）：远程 LOAD（http(s) 等非 file scheme）v1 不支持\n");
    report.push_str("  （设计裁剪，对齐 SERVICE 真实联邦先例 ADR-D9）；多 USING/USING NAMED\n");
    report.push_str(
        "  数据集子句已实现（批 J T3，ADR-J5 同族：USING → FROM 合成，insert-using-01/\n",
    );
    report.push_str("  delete-using-02a/06a 转绿）；\n");
    report.push_str("  DROP ≈ CLEAR（v1 图隐式存在，ADR-E4 偏差登记）；COPY/MOVE/ADD 源图读空\n");
    report.push_str("  统一 no-op（v1 无图注册表无法区分不存在/空图，spec 非 SILENT 应报错，\n");
    report.push_str("  ADR-E4 偏差登记，Debt #11）。\n");
    report.push_str("\n## 钉版本\n\n");
    report.push_str("- W3C rdf-tests commit: `3cbb83bd6d325bcddb1e2496037adb770a9cd769`\n");
    report.push_str("- vendored 路径：`tests/conformance/w3c-sparql11/`（VERSION.txt 同记录）\n");

    let json = serde_json::json!({
        "total": r.total,
        "pass": r.pass,
        "fail": r.fail,
        "exempted": r.exempted,
        "exempted_design_cut": r.exempted_design_cut,
        "raw_pct": raw,
        "raw_gate_pct": RAW_GATE_PCT,
        "adjusted_pct": adj,
        "non_design_cut_pct": non_design_cut_pct,
        "skipped": r.skipped,
        "gate": if ok { "PASS" } else { "FAIL" },
        "failures": r.failures,
    });

    let ledger_dir = workspace_root().join("docs/ledger");
    std::fs::create_dir_all(&ledger_dir).ok();
    let target_dir = workspace_root().join("target");
    std::fs::create_dir_all(&target_dir).ok();
    std::fs::write(ledger_dir.join("conformance-sparql-1.1.md"), &report).unwrap();
    std::fs::write(
        target_dir.join("conformance-sparql.json"),
        serde_json::to_string_pretty(&json).unwrap(),
    )
    .unwrap();

    // 控制台输出实测数字（本地 --nocapture 调试用）
    eprintln!(
        "SPARQL 1.1 suite: total={} pass={} fail={} exempted={}(design_cut={}) raw={raw:.1}% (门禁≥{RAW_GATE_PCT:.0} {}) adj={adj:.1}%",
        r.total, r.pass, r.fail, r.exempted, r.exempted_design_cut,
        if raw_ok { "PASS" } else { "FAIL" }
    );
    for f in &r.failures {
        eprintln!("  FAIL {f}");
    }

    // 硬门禁（CI门禁规则.md §4）：raw<90%（ADR-J4）或 adj<95% 或 非设计裁剪豁免>5% → panic 阻断 CI
    if !raw_ok {
        panic!("SPARQL 1.1 raw 通过率 {raw:.1}% < 90% 停线（ADR-J4，pass={} total={}）——见 docs/ledger/conformance-sparql-1.1.md", r.pass, r.total);
    }
    if over_exempt {
        panic!("SPARQL 1.1 非设计裁剪豁免占比 {non_design_cut_pct:.1}% > 5% 停线——见 docs/ledger/conformance-sparql-1.1.md");
    }
    assert!(
        adj >= 95.0,
        "SPARQL 1.1 suite 调整后通过率 {adj:.1}% < 95%（pass={} total={} exempted={}）——见 docs/ledger/conformance-sparql-1.1.md",
        r.pass,
        r.total,
        r.exempted
    );
}

// 覆盖:批 J 终审深审 I-1（变异锁，非 --ignored——常规 CI 必跑）：
// 门禁判定纯函数 compute_gate 边界单测。红：门禁判定曾被内联在 conf005
// （--ignored，仅 CI 触发），「门禁删除/阈值放宽」变异（如 `let ok = true`、
// raw 90→80）可在常规 CI 存活；绿：判定抽为 w3c::compute_gate 纯函数，
// 本测试钉死全部边界，任何门禁逻辑变异在此显形。
#[test]
fn conf005_gate_compute_mutation_lock() {
    use w3c::Gate;
    // raw 边界：89.9 → FailRaw；90.0（恰阈值）→ 非 FailRaw
    assert_eq!(
        w3c::compute_gate(89.9, 100.0, 0.0),
        Gate::FailRaw,
        "raw 89.9% 必须 FAIL（ADR-J4 停线 90%）"
    );
    assert_ne!(
        w3c::compute_gate(90.0, 100.0, 0.0),
        Gate::FailRaw,
        "raw 90.0% 恰达阈值不得 FAIL"
    );
    // adj 边界：94.9 → FailAdjusted；95.0（恰阈值）→ Pass
    assert_eq!(
        w3c::compute_gate(95.0, 94.9, 0.0),
        Gate::FailAdjusted,
        "adj 94.9% 必须 FAIL（停线 95%）"
    );
    // 非设计裁剪豁免边界：5.1% → OverExempt；5.0%（恰阈值）→ 非 OverExempt
    assert_eq!(
        w3c::compute_gate(95.0, 100.0, 5.1),
        Gate::OverExempt,
        "非设计裁剪豁免 5.1% 必须 OVER-EXEMPT（停线 5%）"
    );
    assert_ne!(
        w3c::compute_gate(95.0, 100.0, 5.0),
        Gate::OverExempt,
        "豁免 5.0% 恰达阈值不得 OVER-EXEMPT"
    );
    // 全过 → Pass（门禁删除变异 = 恒 Pass 的 `let ok = true` 类改动会被上列 FAIL 断言击穿）
    assert_eq!(
        w3c::compute_gate(95.8, 100.0, 0.0),
        Gate::Pass,
        "raw 95.8%/adj 100%/豁免 0 应 PASS（当前实测口径）"
    );
    assert!(w3c::compute_gate(95.8, 100.0, 0.0).is_pass());
}

// 覆盖:批 E 出口标准（W3C update 套件接入，ADR-E7）：
// UpdateEvaluationTest 94 条 + syntax-update 55 条全量转计分，「SPARQL Update v1 裁剪」Skipped 清零
#[test]
fn conf006_update_suite_wired() {
    let m = w3c::load_manifest(&suite_dir().join("manifest-all.ttl")).unwrap();
    let update_eval = m
        .entries
        .iter()
        .filter(|e| e.kind == w3c::TestKind::UpdateEval)
        .count();
    let update_syntax = m
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                w3c::TestKind::PositiveUpdateSyntax | w3c::TestKind::NegativeUpdateSyntax
            )
        })
        .count();
    assert_eq!(
        update_eval, 94,
        "UpdateEvaluationTest 全量接入（add8/basic-update13/clear4/copy6/delete19/delete-data6/delete-insert9/delete-where6/drop4/move6/update-silent13）"
    );
    assert_eq!(
        update_syntax, 55,
        "syntax-update-1(54) + syntax-update-2(1)"
    );
    let skipped_update = m
        .entries
        .iter()
        .filter(|e| matches!(e.kind, w3c::TestKind::Skipped(r) if r.contains("Update")))
        .count();
    assert_eq!(skipped_update, 0, "「SPARQL Update v1 裁剪」Skipped 应清零");
}

// 覆盖:批 E T5 质量评审 Minor2（DESIGN_CUT_CATEGORIES 常量 vs CI门禁规则.md §5
// 双处同步的机器锁定——批 D T9 曾发生文档漏登治理缺口（deed1d5 单独补登），
// 本测试防再次漂移：两处类别集合必须完全相等）
#[test]
fn conf_design_cut_categories_synced_with_ci_rule() {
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

    // CI门禁规则.md §5 有两张类别表：RDF 1.1 表（4 列格式同 SPARQL 1.1 表，
    // 涉及套件列无「sparql11」字样）与 SPARQL 1.1 表（13 行，涉及套件列均含
    // 「sparql11」）。只抽取 SPARQL 1.1 表：行以 | 开头且含「sparql11」，
    // 取第一列（类别名），剥除反引号修饰。
    let rule = std::fs::read_to_string(&ci_rule_path).expect("read CI门禁规则.md");
    let mut doc_cats: Vec<String> = Vec::new();
    for line in rule.lines() {
        let line = line.trim();
        if line.starts_with('|') && line.contains("sparql11") {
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
        "DESIGN_CUT_CATEGORIES 与 CI门禁规则.md §5 类别集合不一致（须双处同步）"
    );
}
