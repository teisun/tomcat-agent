use super::*;

fn repository(root: &Path) -> PathBuf {
    let repo = root.join("repo with spaces");
    fs::create_dir(&repo).unwrap();
    git(&repo, ["init", "--quiet"]).unwrap();
    git(
        &repo,
        [
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "base",
        ],
    )
    .unwrap();
    repo
}

#[test]
fn worker_owns_one_branch_and_never_discards_dirty_files() {
    let temp = tempfile::tempdir().unwrap();
    let repo = repository(temp.path());
    let subdir = repo.join("subdir");
    fs::create_dir(&subdir).unwrap();
    fs::write(repo.join("pending"), "source only").unwrap();
    let root = temp.path().join("workers");
    let mut w = WorkerWorkspace::prepare(&root, &subdir, "parent-child-worker-a1b2").unwrap();
    assert_eq!(w.base_commit, git(&repo, ["rev-parse", "HEAD"]).unwrap());
    assert_eq!(w.repo, canonicalize(&repo).unwrap());
    w.create().unwrap();
    assert!(!w.worktree_path.join("pending").exists());
    assert_eq!(
        git(&w.worktree_path, ["branch", "--show-current"]).unwrap(),
        w.branch
    );
    fs::write(w.worktree_path.join("dirty"), "keep me").unwrap();
    let retained = w.finish();
    assert!(retained["uncommitted"].as_str().unwrap().contains("dirty"));
    assert_eq!(
        fs::read_to_string(w.worktree_path.join("dirty")).unwrap(),
        "keep me"
    );
    git(&w.worktree_path, ["add", "dirty"]).unwrap();
    git(
        &w.worktree_path,
        [
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-m",
            "worker result",
        ],
    )
    .unwrap();
    let finished = w.finish();
    assert!(finished["worktreePath"].is_null());
    assert_eq!(finished["commitCount"], 1);
    assert_eq!(
        finished["headCommit"],
        git(&repo, ["rev-parse", &w.branch]).unwrap()
    );
    assert!(!w.worktree_path.exists());
    assert_eq!(git(&repo, ["rev-parse", "HEAD"]).unwrap(), w.base_commit);
    assert!(repo.join("pending").is_file());
    assert_eq!(w.merge_state().unwrap(), "unmerged");
    git(&repo, ["merge", "--ff-only", &w.branch]).unwrap();
    assert_eq!(w.merge_state().unwrap(), "merged");
    git(&repo, ["branch", "-d", &w.branch]).unwrap();
    assert_eq!(w.merge_state().unwrap(), "gone");
    let head = finished["headCommit"].as_str().unwrap();
    git(&repo, ["checkout", "--detach", &w.base_commit]).unwrap();
    assert!(w.reopen(Some(head)).is_err());
    assert_eq!(w.merge_state().unwrap(), "gone");
    git(&repo, ["checkout", "--detach", head]).unwrap();
    assert!(w.reopen(None).is_err());
    w.reopen(Some(head)).unwrap();
    assert_eq!(w.base_commit, head);
    assert_eq!(git(&w.worktree_path, ["rev-parse", "HEAD"]).unwrap(), head);
    assert!(WorkerWorkspace::prepare(&root, temp.path(), "not-a-repo").is_err());
    assert!(WorkerWorkspace::prepare(&root, &repo, "../escape").is_err());
}

#[tokio::test]
async fn worker_slot_env_is_private_and_leases_recycle() {
    let temp = tempfile::tempdir().unwrap();
    let repo = repository(temp.path());
    let root = temp.path().join("worktrees");
    let w = WorkerWorkspace::prepare(&root, &repo, "worker-1").unwrap();
    let one = WorkerSlot::reserve(&root).unwrap();
    let two = WorkerSlot::reserve(&root).unwrap();
    assert_eq!((one.number, two.number), (1, 2));
    let parent =
        EnvironmentSnapshot::from_values(BTreeMap::from([("PARENT".into(), "inherited".into())]))
            .unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    let env = w.slot_environment(&one, &parent).unwrap();
    assert_eq!(env.get("TOMCAT_WORKER_SLOT"), Some("1"));
    let rest: Vec<_> = (3..=16)
        .map(|_| WorkerSlot::reserve(&root).unwrap())
        .collect();
    for slot in [&one, &two, &rest[5]] {
        let base = w.slot_environment(slot, &parent).unwrap();
        let env=super::super::worker_env::evaluate("TEST_PORT=$((3000 + TOMCAT_WORKER_SLOT * 10))\nDIR=\"${TOMCAT_WORKTREE}/my resources\"\nLABEL=${PARENT:?missing}", &repo,base,&token).await.unwrap();
        assert_eq!(
            env.get("TEST_PORT").unwrap().parse::<u16>().unwrap(),
            3000 + u16::from(slot.number) * 10
        );
        assert_eq!(env.get("LABEL"), Some("inherited"));
        assert_eq!(
            env.get("DIR").unwrap(),
            format!("{}/my resources", w.worktree_path.display())
        );
    }
    assert_eq!(parent.get("TEST_PORT"), None);
    for (script, reason) in [
        ("TEST_PORT=${MISSING:?need-test-port}", "need-test-port"),
        ("TOMCAT_WORKER_SLOT=99", "TOMCAT_WORKER_SLOT"),
        ("exit 0", "snapshots"),
    ] {
        let err = super::super::worker_env::evaluate(script, &repo, env.clone(), &token)
            .await
            .unwrap_err();
        assert!(err.contains(reason), "{err}");
    }
    assert!(WorkerSlot::reserve(&root).is_err());
    drop(one);
    assert_eq!(WorkerSlot::reserve(&root).unwrap().number, 1);
}
