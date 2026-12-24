use super::super::file_store::{
    create_plan_file, lock_path_for, read_plan, update_plan_locked, write_plan, PlanError,
    PlanFile, TodoItem, TodoKind, TodoStatus,
};
use super::sample_frontmatter;
use fs2::FileExt;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn todo_kind_round_trips_and_missing_kind_defaults_to_work() {
    let legacy: TodoItem = serde_json::from_value(serde_json::json!({
        "id": "legacy",
        "content": "old plan item",
        "status": "pending",
    }))
    .unwrap();
    assert_eq!(legacy.kind, TodoKind::Work);
    assert!(legacy.evidence.is_empty());

    let acceptance = TodoItem {
        id: "acceptance".into(),
        content: "验收".into(),
        status: TodoStatus::Pending,
        evidence: Vec::new(),
        kind: TodoKind::Acceptance,
    };
    assert_eq!(
        serde_json::from_value::<TodoItem>(serde_json::to_value(&acceptance).unwrap()).unwrap(),
        acceptance
    );
}

fn temp_plans_dir() -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "tomcat_plan_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn concurrent_creators_never_replace_a_plan_or_leave_local_locks() {
    let _guard = crate::test_support::home_env_lock().lock().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("nested/custom.plan.md");
    let lock = lock_path_for(&path).unwrap();
    let results = std::thread::scope(|s| {
        let create = |body: &str| {
            let plan = PlanFile {
                frontmatter: sample_frontmatter(),
                body: body.into(),
            };
            create_plan_file(&path, &plan, 2000)
        };
        let a = s.spawn(move || create("first"));
        let b = s.spawn(move || create("second"));
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(results.iter().any(|r| matches!(r, Err(PlanError::Io(e))
        if e.kind() == std::io::ErrorKind::AlreadyExists && e.to_string().contains("Plan already exists"))));
    let saved = read_plan(&path).unwrap();
    assert_eq!(
        saved.body.trim(),
        if results[0].is_ok() {
            "first"
        } else {
            "second"
        }
    );
    assert_eq!(lock_path_for(&path).unwrap(), lock);
    assert!(lock.is_file() && lock.parent().unwrap().ends_with("plans/.locks"));
    assert!(lock.file_stem().unwrap().len() == 64);
    write_plan(&path, &saved, 2000).unwrap();
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn write_plan_writes_and_reads_back_atomically() {
    let dir = temp_plans_dir();
    let path = dir.join("demo_plan_1.plan.md");
    let plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## Goal\n\nbody text\n".into(),
    };
    write_plan(&path, &plan, 2000).unwrap();
    let parsed = read_plan(&path).unwrap();
    assert_eq!(parsed.frontmatter.plan_id, "demo_plan_1");
    assert_eq!(parsed.body.trim(), "## Goal\n\nbody text".trim());

    let entries: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    let leftover_tmp: Vec<_> = entries
        .iter()
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(
        leftover_tmp.is_empty(),
        "tmp 文件不应残留：{leftover_tmp:?}"
    );
}

#[cfg(unix)]
#[test]
fn plan_writes_respect_umask_and_preserve_existing_permissions() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let _guard = crate::test_support::home_env_lock().lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.plan.md");
    let plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## Original\n".into(),
    };
    // Compare with ordinary creation instead of changing the process-wide umask.
    let control = fs::File::create(dir.path().join("control")).unwrap();
    let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    create_plan_file(&path, &plan, 2000).unwrap();
    assert_eq!(
        mode(),
        control.metadata().unwrap().permissions().mode() & 0o777
    );

    for expected in [0o664, 0o600] {
        fs::set_permissions(&path, Permissions::from_mode(expected)).unwrap();
        write_plan(&path, &plan, 2000).unwrap();
        assert_eq!(mode(), expected);
        update_plan_locked(&path, 2000, |current| {
            current.body.push_str("updated\n");
            Ok::<_, PlanError>(())
        })
        .unwrap();
        assert_eq!(mode(), expected);
    }
}

#[test]
fn write_plan_overwrites_existing_atomically() {
    let dir = temp_plans_dir();
    let path = dir.join("demo_plan_1.plan.md");
    let mut plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## V1\n".into(),
    };
    write_plan(&path, &plan, 2000).unwrap();

    plan.body = "## V2 overwritten\n".into();
    write_plan(&path, &plan, 2000).unwrap();

    let parsed = read_plan(&path).unwrap();
    assert!(parsed.body.contains("V2 overwritten"));
}

#[test]
fn write_plan_atomic_rename_recovers_when_tmp_leftover_exists() {
    let dir = temp_plans_dir();
    let path = dir.join("demo_plan_1.plan.md");
    std::fs::write(dir.join(".demo_plan_1.plan.md.tmp.999"), "stale junk").unwrap();
    let plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## fresh\n".into(),
    };
    write_plan(&path, &plan, 2000).unwrap();
    let parsed = read_plan(&path).unwrap();
    assert_eq!(parsed.frontmatter.plan_id, "demo_plan_1");
    assert!(path.exists());
}

#[test]
fn plan_file_lock_timeout_returns_lock_busy() {
    let dir = temp_plans_dir();
    let path = dir.join("demo_plan_1.plan.md");
    let _guard = crate::test_support::home_env_lock().lock().unwrap();
    let lock_path = lock_path_for(&path).unwrap();
    std::fs::create_dir_all(lock_path.parent().unwrap()).unwrap();

    let lock_path_clone = lock_path.clone();
    let holder = Arc::new(std::sync::Mutex::new(()));
    let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started_signal = Arc::clone(&started);
    let handle = std::thread::spawn(move || {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path_clone)
            .unwrap();
        file.lock_exclusive().unwrap();
        started_signal.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(600));
        let _ = FileExt::unlock(&file);
        let _ = holder;
    });
    while !started.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: String::new(),
    };
    let start = Instant::now();
    let err = write_plan(&path, &plan, 100).expect_err("应 LockBusy");
    let elapsed = start.elapsed();
    assert!(
        matches!(err, PlanError::LockBusy { waited_ms, .. } if waited_ms >= 80),
        "got {err:?}"
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "elapsed={:?}",
        elapsed
    );
    handle.join().unwrap();
}

#[test]
fn plan_file_lock_is_exclusive_serialized_via_lock() {
    let dir = temp_plans_dir();
    let path = dir.join("demo_plan_1.plan.md");
    let plan1 = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## A\n".into(),
    };
    let plan2 = {
        let mut frontmatter = sample_frontmatter();
        frontmatter.todos[0].status = TodoStatus::Completed;
        PlanFile {
            frontmatter,
            body: "## B\n".into(),
        }
    };

    let path1 = path.clone();
    let path2 = path.clone();
    let t1 = std::thread::spawn(move || write_plan(&path1, &plan1, 5000));
    let t2 = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(10));
        write_plan(&path2, &plan2, 5000)
    });
    t1.join().unwrap().unwrap();
    t2.join().unwrap().unwrap();

    let parsed = read_plan(&path).unwrap();
    assert!(parsed.body.contains("## A") || parsed.body.contains("## B"));
}

#[test]
fn update_plan_locked_preserves_incremental_updates_under_concurrency() {
    // This checks for lost updates, not lock latency. The separate LockBusy
    // test owns the deadline contract; runners can stall during file sync.
    const LOCK_TIMEOUT_MS: u64 = 15_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo_plan_1.plan.md");
    let plan = PlanFile {
        frontmatter: sample_frontmatter(),
        body: "## seed\n".into(),
    };
    write_plan(&path, &plan, LOCK_TIMEOUT_MS).unwrap();

    let start = Arc::new(std::sync::Barrier::new(2));
    let start_a = Arc::clone(&start);
    let p1 = path.clone();
    let p2 = path.clone();
    let h1 = std::thread::spawn(move || {
        start_a.wait();
        for i in 0..5 {
            update_plan_locked(&p1, LOCK_TIMEOUT_MS, |plan| {
                plan.frontmatter.todos.push(TodoItem {
                    id: format!("a-{i}"),
                    content: format!("a-{i}"),
                    status: TodoStatus::Pending,
                    evidence: Vec::new(),
                    kind: Default::default(),
                });
                Ok::<_, std::convert::Infallible>(())
            })
            .unwrap();
        }
    });
    let h2 = std::thread::spawn(move || {
        start.wait();
        for i in 0..5 {
            update_plan_locked(&p2, LOCK_TIMEOUT_MS, |plan| {
                plan.frontmatter.todos.push(TodoItem {
                    id: format!("b-{i}"),
                    content: format!("b-{i}"),
                    status: TodoStatus::Pending,
                    evidence: Vec::new(),
                    kind: Default::default(),
                });
                Ok::<_, std::convert::Infallible>(())
            })
            .unwrap();
        }
    });
    h1.join().unwrap();
    h2.join().unwrap();

    let parsed = read_plan(&path).unwrap();
    let ids: std::collections::BTreeSet<_> = parsed
        .frontmatter
        .todos
        .iter()
        .map(|todo| todo.id.as_str())
        .collect();
    assert_eq!(ids.len(), 12, "应保留原始 2 个 todo + 10 个并发增量更新");
    assert!(ids.contains("t1"));
    assert!(ids.contains("t2"));
    for i in 0..5 {
        assert!(ids.contains(format!("a-{i}").as_str()));
        assert!(ids.contains(format!("b-{i}").as_str()));
    }
}
