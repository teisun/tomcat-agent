use super::super::file_store::{
    parse_plan_file, serialize_plan_file, PlanError, PlanFile, PlanFileState, TodoItem, TodoStatus,
};
use super::sample_frontmatter;

#[test]
fn code_review_state_round_trips_and_defaults_for_legacy_files() {
    let mut frontmatter = sample_frontmatter();
    frontmatter.code_review_rounds = 2;
    frontmatter.code_review_open_findings = vec![crate::core::plan_runtime::Finding::new(
        "P1".into(),
        "runtime".into(),
        "missing regression coverage".into(),
    )
    .with_reference("F01")];
    frontmatter.code_review_disputed_findings = vec![crate::core::plan_runtime::DisputedFinding {
        reference: "F02".into(),
        severity: "P1".into(),
        area: "compatibility".into(),
        note: "legacy protocol stays enabled".into(),
        resolution: "wontfix".into(),
        reason: "explicit product trade-off".into(),
    }];
    let plan = PlanFile {
        frontmatter: frontmatter.clone(),
        body: String::new(),
    };

    let parsed = parse_plan_file(&serialize_plan_file(&plan).expect("serialize")).expect("parse");
    assert_eq!(parsed.frontmatter.code_review_rounds, 2);
    assert_eq!(
        parsed.frontmatter.code_review_open_findings,
        frontmatter.code_review_open_findings
    );
    assert_eq!(
        parsed.frontmatter.code_review_disputed_findings,
        frontmatter.code_review_disputed_findings
    );

    let legacy = parse_plan_file(
        "---\nplan_id: legacy\ngoal: g\nstate: planning\ncreated_at: t\nschema_version: 1\ntodos: []\n---\n",
    )
    .expect("legacy plan remains readable");
    assert_eq!(legacy.frontmatter.code_review_rounds, 0);
    assert!(legacy.frontmatter.code_review_open_findings.is_empty());
    assert!(legacy.frontmatter.code_review_disputed_findings.is_empty());
}

#[test]
fn plan_file_round_trip_frontmatter() {
    let plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## Goal\n\nThis is the goal.\n".to_string(),
    };
    let text = serialize_plan_file(&plan).expect("serialize");
    assert!(text.starts_with("---\n"));
    assert!(text.contains("plan_id: demo_plan_1"));
    assert!(text.contains("schema_version: 1"));
    let parsed = parse_plan_file(&text).expect("parse");
    assert_eq!(parsed.frontmatter.plan_id, "demo_plan_1");
    assert_eq!(parsed.frontmatter.state, PlanFileState::Planning);
    assert_eq!(parsed.frontmatter.todos.len(), 2);
    assert_eq!(parsed.frontmatter.todos[1].status, TodoStatus::InProgress);
    assert_eq!(parsed.body.trim(), "## Goal\n\nThis is the goal.".trim());
}

#[test]
fn crlf_plan_checked_out_by_git_parses_and_writes_back_as_lf() {
    let plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## Goal\n\nThis is the goal.\n".to_string(),
    };
    let lf = serialize_plan_file(&plan).expect("serialize");
    let crlf = lf.replace('\n', "\r\n");

    let parsed = parse_plan_file(&crlf).expect("CRLF plan must parse");
    assert_eq!(parsed.frontmatter.plan_id, "demo_plan_1");
    assert_eq!(parsed.body, "## Goal\n\nThis is the goal.\n");
    let written = serialize_plan_file(&parsed).expect("serialize again");
    assert!(!written.contains('\r'));
    assert_eq!(written, lf);
}

#[test]
fn plan_file_round_trip_preserves_unknown_keys() {
    let mut frontmatter = sample_frontmatter();
    let mut extra = serde_yaml::Mapping::new();
    extra.insert(
        serde_yaml::Value::String("future_field".into()),
        serde_yaml::Value::String("forward-compat".into()),
    );
    frontmatter.unknown = extra;
    let plan = PlanFile {
        frontmatter,
        body: String::new(),
    };
    let text = serialize_plan_file(&plan).unwrap();
    assert!(
        text.contains("future_field: forward-compat"),
        "unknown 字段必须 round-trip：\n{text}"
    );
    let parsed = parse_plan_file(&text).unwrap();
    assert_eq!(
        parsed
            .frontmatter
            .unknown
            .get(serde_yaml::Value::String("future_field".into())),
        Some(&serde_yaml::Value::String("forward-compat".into()))
    );
}

#[test]
fn plan_file_missing_required_field_returns_error() {
    let yaml_missing_plan_id =
        "---\ngoal: g\nstate: planning\ncreated_at: t\nschema_version: 1\ntodos: []\n---\n";
    let err = parse_plan_file(yaml_missing_plan_id).expect_err("缺 plan_id 应失败");
    matches!(
        err,
        PlanError::YamlParse(_) | PlanError::MissingField { .. }
    );

    let yaml_empty_plan_id =
        "---\nplan_id: \"\"\ngoal: g\nstate: planning\ncreated_at: t\nschema_version: 1\ntodos: []\n---\n";
    let err = parse_plan_file(yaml_empty_plan_id).expect_err("空 plan_id 应失败");
    match &err {
        PlanError::MissingField { field } => assert_eq!(field, "plan_id"),
        other => panic!("expected MissingField(plan_id), got {other:?}"),
    }

    let yaml_empty_goal =
        "---\nplan_id: x\ngoal: \"\"\nstate: planning\ncreated_at: t\nschema_version: 1\ntodos: []\n---\n";
    let err = parse_plan_file(yaml_empty_goal).expect_err("空 goal 应失败");
    match &err {
        PlanError::MissingField { field } => assert_eq!(field, "goal"),
        other => panic!("expected MissingField(goal), got {other:?}"),
    }
}

#[test]
fn plan_file_schema_version_v1_locked() {
    let yaml = "---\nplan_id: x\ngoal: g\nstate: planning\ncreated_at: t\nschema_version: 2\ntodos: []\n---\n";
    let err = parse_plan_file(yaml).expect_err("schema_version=2 应被拒");
    assert!(
        matches!(
            err,
            PlanError::SchemaVersion {
                actual: 2,
                expected: 1
            }
        ),
        "expected SchemaVersion(2,1), got {err:?}"
    );
}

#[test]
fn ordinary_reads_preserve_all_gate_in_progress_states() {
    let plan_text = "---\nplan_id: plan\ngoal: g\nstate: executing\ncreated_at: t\nschema_version: 1\ntodos:\n  - id: gate-review\n    content: \"[gate] review\"\n    status: in_progress\n    kind: gate_code_review\n  - id: gate-acceptance\n    content: \"[gate] Acceptance\"\n    status: in_progress\n    kind: gate_acceptance\n---\n";

    let parsed = parse_plan_file(plan_text).expect("plan remains readable");

    assert_eq!(parsed.frontmatter.todos[0].status, TodoStatus::InProgress);
    assert_eq!(parsed.frontmatter.todos[1].status, TodoStatus::InProgress);
    assert!(parsed
        .frontmatter
        .todos
        .iter()
        .all(|todo| todo.kind == crate::core::plan_runtime::file_store::TodoKind::Unknown));
}

#[test]
fn worker_assignment_roundtrips_and_rejects_invalid_owners() {
    use super::super::file_store::TodoKind;
    let mut plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: String::new(),
    };
    assert!(!serialize_plan_file(&plan).unwrap().contains("worker:"));
    plan.frontmatter.todos[0].worker = Some("Jerry".into());
    let parsed = parse_plan_file(&serialize_plan_file(&plan).unwrap()).unwrap();
    assert_eq!(parsed.frontmatter.todos[0].worker.as_deref(), Some("Jerry"));
    for invalid in ["".into(), "a\nb".into(), "x".repeat(33)] {
        plan.frontmatter.todos[0].worker = Some(invalid);
        assert!(serialize_plan_file(&plan).is_err());
    }
    plan.frontmatter.todos[0].kind = TodoKind::Acceptance;
    plan.frontmatter.todos[0].worker = Some("Jerry".into());
    assert!(serialize_plan_file(&plan).is_err());
}

#[test]
fn acceptance_in_progress_survives_serialize_and_parse_round_trip() {
    let mut frontmatter = sample_frontmatter();
    frontmatter.todos.push(TodoItem {
        id: "acceptance".into(),
        content: "验收".into(),
        status: TodoStatus::InProgress,
        worker: None,
        evidence: Vec::new(),
        kind: crate::core::plan_runtime::file_store::TodoKind::Acceptance,
    });
    let plan = PlanFile {
        frontmatter,
        body: String::new(),
    };

    let parsed = parse_plan_file(&serialize_plan_file(&plan).expect("serialize acceptance"))
        .expect("parse acceptance");
    assert_eq!(
        parsed.frontmatter.todos.last().map(|todo| todo.status),
        Some(TodoStatus::InProgress)
    );
}

#[test]
fn plan_file_rejects_more_than_three_in_progress_on_write() {
    let mut frontmatter = sample_frontmatter();
    for id in ["t3", "t4", "t5"] {
        frontmatter.todos.push(TodoItem {
            id: id.into(),
            content: format!("另一个 in_progress: {id}"),
            status: TodoStatus::InProgress,
            worker: None,
            evidence: Vec::new(),
            kind: Default::default(),
        });
    }
    let plan = PlanFile {
        frontmatter,
        body: String::new(),
    };
    let err = serialize_plan_file(&plan).expect_err("应拒超过三个 in_progress");
    assert!(
        matches!(err, PlanError::MultipleInProgress { count: 4 }),
        "got {err:?}"
    );
}

#[test]
fn plan_file_rejects_duplicate_todo_ids_on_write() {
    let mut frontmatter = sample_frontmatter();
    frontmatter.todos.push(TodoItem {
        id: "t1".into(),
        content: "dup".into(),
        status: TodoStatus::Pending,
        worker: None,
        evidence: Vec::new(),
        kind: Default::default(),
    });
    let plan = PlanFile {
        frontmatter,
        body: String::new(),
    };
    let err = serialize_plan_file(&plan).expect_err("应拒重复 id");
    match &err {
        PlanError::DuplicateTodoId { id } => assert_eq!(id, "t1"),
        other => panic!("expected DuplicateTodoId, got {other:?}"),
    }
}

#[test]
fn plan_file_frontmatter_delim_missing_returns_error() {
    let err = parse_plan_file("not yaml at all\n").expect_err("无 --- 应失败");
    assert!(
        matches!(err, PlanError::FrontmatterDelimMissing),
        "got {err:?}"
    );

    let err = parse_plan_file("---\nplan_id: x\n").expect_err("缺结尾 --- 应失败");
    assert!(
        matches!(err, PlanError::FrontmatterDelimMissing),
        "got {err:?}"
    );
}
