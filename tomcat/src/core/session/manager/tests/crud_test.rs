//! # `SessionManager` 基础 CRUD / store / transcript 路径测试
//!
//! 覆盖：
//!
//! - `create_session` / `list_sessions` / `delete_session` / `get_session`：
//!   会话条目的增删查改。
//! - `load_store` / `from_sessions_dir`：磁盘存储的初始/解析状态。
//! - `transcript_path` / `read_session_header` / `current_transcript_path`
//!   等只读查询。
//! - `get_entry` / `get_children` / `get_leaf_entry` / `get_branch`：transcript
//!   只读 API 在空/有内容场景的退化值。
//! - `update_session`：闭包式字段更新与 `updated_at` 单调递增。

use super::super::*;
use super::mocks::temp_sessions_dir;
use crate::core::session::user_message_sidecar::user_message_sidecar_path;

#[test]
fn delete_session_discards_only_its_file_baselines_and_preheat_cache() {
    let temp = tempfile::tempdir().unwrap();
    let manager = SessionManager::new(temp.path().to_path_buf());
    let first = manager.new_current_session(None).unwrap();
    let second = manager.new_current_session(None).unwrap();
    let first_dir = crate::core::checkpoint::file_baselines::session_dir(
        &manager.transcript_path(&first.session_id),
    );
    let second_dir = crate::core::checkpoint::file_baselines::session_dir(
        &manager.transcript_path(&second.session_id),
    );
    for dir in [&first_dir, &second_dir] {
        std::fs::create_dir_all(dir.join("u")).unwrap();
        std::fs::write(dir.join("u/baselines.jsonl"), "fixture").unwrap();
    }
    let first_cache = crate::core::session::preheat_cache::preheat_cache_path(
        &manager.transcript_path(&first.session_id),
    );
    let second_cache = crate::core::session::preheat_cache::preheat_cache_path(
        &manager.transcript_path(&second.session_id),
    );
    std::fs::write(&first_cache, "private summary").unwrap();
    std::fs::write(&second_cache, "other summary").unwrap();
    manager.delete_session(&first.session_id).unwrap();
    assert!(!first_dir.exists());
    assert!(second_dir.join("u/baselines.jsonl").exists());
    assert!(!first_cache.exists());
    assert_eq!(
        std::fs::read_to_string(&second_cache).unwrap(),
        "other summary"
    );
}

#[test]
fn legacy_entries_remain_local_and_listing_does_not_migrate_them() {
    use crate::core::session::{scope::Repository, SessionScope};
    let dir = tempfile::tempdir().unwrap();
    let manager = |key: &str| {
        SessionManager::new_scoped(
            dir.path().to_owned(),
            SessionScope {
                key: key.to_owned(),
                repository: Some(Repository {
                    common_dir: dir.path().join(".git"),
                    worktree: key == "task",
                }),
            },
        )
    };
    let main = manager("main");
    let task = manager("task");
    let legacy = main.create_session("task", None).unwrap();
    let linked = task.new_current_session(None).unwrap();
    let original = std::fs::read(main.store_path()).unwrap();
    assert!(legacy.repository.is_none());
    assert_eq!(main.list_sessions().unwrap().len(), 1);
    assert_eq!(task.list_sessions().unwrap().len(), 2);
    assert!(main.manager_for_visible(&legacy.session_id).is_err());
    assert!(task
        .manager_for_visible(&legacy.session_id)
        .unwrap()
        .is_some());
    let bound = main
        .manager_for_visible(&linked.session_id)
        .unwrap()
        .unwrap();
    assert_eq!(bound.scope(), task.scope());
    assert_eq!(std::fs::read(main.store_path()).unwrap(), original);
}

#[test]
fn create_session_and_list() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    let entry = mgr.create_session(key, Some("/tmp".to_string())).unwrap();
    assert!(!entry.session_id.is_empty());
    assert!(entry.updated_at > 0);
    let list = mgr.list_sessions().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].0, entry.session_id);
    assert_eq!(list[0].1.session_key, key);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_root_roundtrips_through_store_and_transcript() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let entry = mgr
        .create_session_with_project_root(
            mgr.current_session_key(),
            Some("/workspace/src".to_string()),
            Some("/workspace".to_string()),
        )
        .unwrap();

    assert_eq!(entry.project_root.as_deref(), Some("/workspace"));
    assert_eq!(
        mgr.get_session_by_id(&entry.session_id)
            .unwrap()
            .and_then(|stored| stored.project_root),
        Some("/workspace".to_string())
    );
    let header =
        crate::core::session::transcript::read_header(&mgr.transcript_path(&entry.session_id))
            .unwrap();
    assert_eq!(header.project_root.as_deref(), Some("/workspace"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn detached_session_is_listable_without_changing_durable_or_pinned_current() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let current = mgr
        .new_current_session(Some("/tmp/source".to_string()))
        .unwrap();
    mgr.pin_session(&current.session_id).unwrap();
    let durable_before = mgr
        .load_store()
        .unwrap()
        .current
        .get(mgr.current_session_key())
        .cloned();
    let pinned_before = mgr.current_session_id().unwrap();

    let detached = mgr
        .create_detached_session(mgr.current_session_key(), Some("/tmp/source".to_string()))
        .unwrap();

    assert_ne!(detached.session_id, current.session_id);
    assert_eq!(
        mgr.load_store()
            .unwrap()
            .current
            .get(mgr.current_session_key())
            .cloned(),
        durable_before,
    );
    assert_eq!(mgr.current_session_id().unwrap(), pinned_before);
    assert!(mgr
        .list_session_ids()
        .unwrap()
        .contains(&detached.session_id));
    assert!(mgr.transcript_path(&detached.session_id).exists());
    let sidecar_path = user_message_sidecar_path(&mgr.transcript_path(&detached.session_id));
    std::fs::write(&sidecar_path, "sidecar cache").unwrap();
    assert!(
        !mgr.list_session_ids()
            .unwrap()
            .contains(&format!("{}.user_messages", detached.session_id)),
        "派生 sidecar 不得被列为独立 session"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_current_session_repoints_default_key_and_keeps_history() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());

    let first = mgr
        .new_current_session(Some("/tmp/one".to_string()))
        .expect("first session");
    let second = mgr
        .new_current_session(Some("/tmp/two".to_string()))
        .expect("second session");

    assert_ne!(first.session_id, second.session_id);
    assert_eq!(
        mgr.current_session_id().unwrap().as_deref(),
        Some(second.session_id.as_str())
    );
    let ids = mgr.list_session_ids().unwrap();
    assert!(ids.contains(&first.session_id));
    assert!(ids.contains(&second.session_id));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_current_to_session_id_repoints_default_key() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());

    let first = mgr.new_current_session(None).expect("first");
    let second = mgr.new_current_session(None).expect("second");
    assert_eq!(
        mgr.current_session_id().unwrap().as_deref(),
        Some(second.session_id.as_str())
    );

    let switched = mgr
        .switch_current_to_session_id(&first.session_id)
        .expect("switch to first");
    assert_eq!(switched.session_id, first.session_id);
    assert_eq!(
        mgr.current_session_id().unwrap().as_deref(),
        Some(first.session_id.as_str())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_store_empty_when_no_file() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let store = mgr.load_store().unwrap();
    assert!(store.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn managers_sharing_a_store_path_wait_for_the_same_write_lock() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first = SessionManager::new(dir.clone());
    first
        .create_session(first.current_session_key(), None)
        .expect("create current session");
    let second = SessionManager::new(dir.clone());
    let session_key = second.current_session_key().to_string();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    // Acquire the real store lock before starting the competitor. Otherwise the
    // worker may complete before the asserted critical section ever begins.
    let worker = crate::core::session::store::with_store_write_lock(first.store_path(), || {
        let worker = std::thread::spawn(move || {
            started_tx.send(()).expect("signal worker start");
            let result = second.update_session(&session_key, |entry| {
                entry.title = Some("must survive selection cleanup".to_string());
            });
            done_tx.send(result).expect("send mutation result");
        });
        started_rx.recv().expect("worker starts while lock is held");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(
            done_rx.try_recv().is_err(),
            "a second manager must not write this sessions.json while its shared lock is held"
        );
        Ok(worker)
    })
    .expect("hold store lock");

    done_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("worker proceeds after lock release")
        .expect("worker update succeeds");
    worker.join().expect("join worker");
    assert_eq!(
        first
            .current_session_entry()
            .expect("read current session")
            .and_then(|entry| entry.title),
        Some("must survive selection cleanup".to_string())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ensure_current_session_rejects_legacy_store_without_overwriting() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("sessions.json"),
        r#"{
  "agent:main:main": {
    "sessionId": "legacy_1",
    "updatedAt": 42,
    "cwd": "/tmp/project"
  }
}"#,
    )
    .unwrap();

    let mgr = SessionManager::new(dir.clone());
    let error = mgr
        .ensure_current_session(Some("/tmp/new".to_string()))
        .expect_err("legacy store must not be reset during a normal read");
    assert!(matches!(error, crate::AppError::Config(_)));
    assert_eq!(
        std::fs::read_to_string(dir.join("sessions.json")).unwrap(),
        r#"{
  "agent:main:main": {
    "sessionId": "legacy_1",
    "updatedAt": 42,
    "cwd": "/tmp/project"
  }
}"#,
        "the unreadable legacy bytes must remain available for manual recovery"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn create_then_get_entries() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    let entries = mgr.get_entries(10).unwrap();
    assert!(entries.is_empty());
    mgr.append_message(serde_json::json!({"role":"user","content":"hi"}))
        .unwrap();
    let entries2 = mgr.get_entries(10).unwrap();
    assert_eq!(entries2.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delete_session_removes_from_store() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    let entry = mgr.create_session(key, None).unwrap();
    let sidecar_path = user_message_sidecar_path(&mgr.transcript_path(&entry.session_id));
    std::fs::write(&sidecar_path, "sidecar cache").unwrap();
    assert_eq!(mgr.list_sessions().unwrap().len(), 1);
    mgr.delete_session(&entry.session_id).unwrap();
    assert!(mgr.list_sessions().unwrap().is_empty());
    assert!(
        !sidecar_path.exists(),
        "删除 session 必须删除同目录的用户输入 sidecar"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn get_session_returns_none_for_unknown_key() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let opt = mgr.get_session("unknown:key").unwrap();
    assert!(opt.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn from_sessions_dir_with_absolute_path() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path_str = dir.to_string_lossy();
    let mgr = SessionManager::from_sessions_dir(path_str.as_ref()).unwrap();
    assert!(mgr.store_path().ends_with("sessions.json"));
    assert!(mgr.load_store().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn transcript_path_format() {
    let dir = temp_sessions_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let p = mgr.transcript_path("sid_123");
    assert!(p.ends_with("sid_123.jsonl"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn get_session_returns_some_after_create() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    let created = mgr.create_session(key, None).unwrap();
    let opt = mgr.get_session(key).unwrap();
    assert!(opt.is_some());
    let entry = opt.unwrap();
    assert_eq!(entry.session_id, created.session_id);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_session_header_after_create() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    let header = mgr.read_session_header().unwrap();
    assert!(header.is_some());
    assert!(!header.unwrap().id.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_session_header_none_when_no_session() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let header = mgr.read_session_header().unwrap();
    assert!(header.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn get_entry_with_session_returns_option() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    mgr.append_message(serde_json::json!({"role":"user","content":"hi"}))
        .unwrap();
    let opt = mgr.get_entry("unknown_id").unwrap();
    assert!(opt.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn get_children_with_session_returns_vec() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    let children = mgr.get_children("parent", 5).unwrap();
    assert!(children.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn get_leaf_entry_with_session_returns_last() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    mgr.append_message(serde_json::json!({"role":"user","content":"hi"}))
        .unwrap();
    let leaf = mgr.get_leaf_entry().unwrap();
    assert!(leaf.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn get_branch_with_session_returns_vec() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    let branch = mgr.get_branch("any_leaf").unwrap();
    assert!(branch.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_session_modifies_store() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    let before = mgr.get_session(key).unwrap().unwrap().updated_at;
    mgr.update_session(key, |e| {
        e.cwd = Some("/updated".to_string());
    })
    .unwrap();
    let after = mgr.get_session(key).unwrap().unwrap();
    assert!(after.updated_at >= before);
    assert_eq!(after.cwd.as_deref(), Some("/updated"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_current_model_updates_override_and_appends_event() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();

    mgr.switch_current_model(Some("openai"), Some("deepseek-v4-flash"), None)
        .unwrap();

    let entry = mgr.get_session(key).unwrap().unwrap();
    assert_eq!(entry.model_override.as_deref(), Some("deepseek-v4-flash"));

    let entries = mgr.get_entries(8).unwrap();
    let model_change = entries
        .into_iter()
        .find_map(|entry| match entry {
            TranscriptEntry::ModelChange(change) => Some(change),
            _ => None,
        })
        .expect("应追加 model_change 事件");
    assert_eq!(model_change.provider.as_deref(), Some("openai"));
    assert_eq!(model_change.model_id.as_deref(), Some("deepseek-v4-flash"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_effort_survives_same_model_and_clears_atomically_when_switching() {
    let dir = tempfile::tempdir().unwrap();
    let mgr = SessionManager::new(dir.path().to_path_buf());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();
    mgr.update_session(key, |entry| entry.thinking_level = Some("high".into()))
        .unwrap();
    mgr.switch_current_model(None, Some("default-model"), Some("default-model"))
        .unwrap();
    assert_eq!(
        mgr.current_session_entry()
            .unwrap()
            .unwrap()
            .thinking_level
            .as_deref(),
        Some("high")
    );
    mgr.switch_current_model(None, Some("default-model"), Some("default-model"))
        .unwrap();
    assert_eq!(
        mgr.current_session_entry()
            .unwrap()
            .unwrap()
            .thinking_level
            .as_deref(),
        Some("high")
    );
    mgr.switch_current_model(None, Some("other-model"), Some("default-model"))
        .unwrap();
    let reloaded = SessionManager::new(dir.path().to_path_buf())
        .current_session_entry()
        .unwrap()
        .unwrap();
    assert_eq!(reloaded.model_override.as_deref(), Some("other-model"));
    assert_eq!(reloaded.thinking_level, None);
}

#[test]
fn pin_only_applies_to_the_manager_scope_key() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let code_mgr = SessionManager::new_scoped(dir.clone(), "agent:test:code".to_string());
    let code_entry = code_mgr.new_current_session(None).expect("code session");
    code_mgr.pin_session(&code_entry.session_id).unwrap();

    let claw_mgr = SessionManager::new_scoped(dir.clone(), "agent:test:claw".to_string());
    let claw_entry = claw_mgr.new_current_session(None).expect("claw session");

    let other_scope = code_mgr
        .get_session(claw_mgr.current_session_key())
        .unwrap()
        .expect("other scope should still resolve from current map");
    assert_eq!(other_scope.session_id, claw_entry.session_id);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clone_shares_pin_and_ignores_external_repoint() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mgr = SessionManager::new(dir.clone());
    let original = mgr
        .new_current_session(Some("/tmp/original".to_string()))
        .expect("original session");
    let clone = mgr.clone();
    mgr.pin_session(&original.session_id).unwrap();

    let external = SessionManager::new_scoped(dir.clone(), mgr.current_session_key().to_string());
    let hijacked = external
        .new_current_session(Some("/tmp/hijacked".to_string()))
        .expect("hijacked session");
    assert_ne!(original.session_id, hijacked.session_id);

    assert_eq!(
        clone.current_session_id().unwrap().as_deref(),
        Some(original.session_id.as_str())
    );
    assert_eq!(
        clone
            .current_session_entry()
            .unwrap()
            .map(|entry| entry.session_id),
        Some(original.session_id.clone())
    );
    assert_eq!(
        clone.current_transcript_path().unwrap(),
        Some(clone.transcript_path(&original.session_id))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn append_message_stays_on_pinned_transcript_after_external_repoint() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mgr = SessionManager::new(dir.clone());
    let original = mgr.new_current_session(None).expect("original session");
    mgr.pin_session(&original.session_id).unwrap();

    let external = SessionManager::new_scoped(dir.clone(), mgr.current_session_key().to_string());
    let hijacked = external
        .new_current_session(None)
        .expect("hijacked session");

    mgr.append_message(serde_json::json!({"role":"user","content":"hi"}))
        .unwrap();

    assert_eq!(
        mgr.current_session_id().unwrap().as_deref(),
        Some(original.session_id.as_str())
    );
    assert_eq!(
        mgr.get_entries_for_session(&original.session_id, 8)
            .unwrap()
            .len(),
        1
    );
    assert!(
        mgr.get_entries_for_session(&hijacked.session_id, 8)
            .unwrap()
            .is_empty(),
        "external repoint must not redirect append traffic"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_current_model_updates_pinned_session_after_external_repoint() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mgr = SessionManager::new(dir.clone());
    let original = mgr.new_current_session(None).expect("original session");
    mgr.pin_session(&original.session_id).unwrap();

    let external = SessionManager::new_scoped(dir.clone(), mgr.current_session_key().to_string());
    let hijacked = external
        .new_current_session(None)
        .expect("hijacked session");

    mgr.switch_current_model(Some("openai"), Some("deepseek-v4-flash"), None)
        .unwrap();

    let original_entry = mgr
        .get_session_by_id(&original.session_id)
        .unwrap()
        .expect("original entry");
    let hijacked_entry = mgr
        .get_session_by_id(&hijacked.session_id)
        .unwrap()
        .expect("hijacked entry");
    assert_eq!(
        original_entry.model_override.as_deref(),
        Some("deepseek-v4-flash")
    );
    assert_eq!(hijacked_entry.model_override, None);

    let original_entries = mgr
        .get_entries_for_session(&original.session_id, 8)
        .unwrap();
    assert!(original_entries.iter().any(|entry| matches!(
        entry,
        TranscriptEntry::ModelChange(change)
            if change.model_id.as_deref() == Some("deepseek-v4-flash")
    )));
    assert!(
        mgr.get_entries_for_session(&hijacked.session_id, 8)
            .unwrap()
            .is_empty(),
        "model change transcript should stay on pinned session"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_current_session_updates_pin_when_manager_is_already_pinned() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mgr = SessionManager::new(dir.clone());
    let first = mgr
        .new_current_session(Some("/tmp/one".to_string()))
        .expect("first session");
    mgr.pin_session(&first.session_id).unwrap();

    let second = mgr
        .new_current_session(Some("/tmp/two".to_string()))
        .expect("second session");

    let external = SessionManager::new_scoped(dir.clone(), mgr.current_session_key().to_string());
    external
        .switch_current_to_session_id(&first.session_id)
        .expect("repoint disk current back to first");

    assert_eq!(
        mgr.current_session_id().unwrap().as_deref(),
        Some(second.session_id.as_str())
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_current_to_session_id_updates_pin_when_manager_is_already_pinned() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mgr = SessionManager::new(dir.clone());
    let first = mgr.new_current_session(None).expect("first session");
    let second = mgr.new_current_session(None).expect("second session");
    mgr.pin_session(&second.session_id).unwrap();

    let switched = mgr
        .switch_current_to_session_id(&first.session_id)
        .expect("switch to first");
    assert_eq!(switched.session_id, first.session_id);

    let external = SessionManager::new_scoped(dir.clone(), mgr.current_session_key().to_string());
    external
        .switch_current_to_session_id(&second.session_id)
        .expect("repoint disk current back to second");

    assert_eq!(
        mgr.current_session_id().unwrap().as_deref(),
        Some(first.session_id.as_str())
    );

    let _ = std::fs::remove_dir_all(&dir);
}
