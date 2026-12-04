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
    let discovered = WorkerWorkspace::repository_root(&subdir).unwrap();
    let mut w = WorkerWorkspace::prepare(&root, discovered, "parent-child-worker-a1b2").unwrap();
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
    assert!(WorkerWorkspace::repository_root(temp.path()).is_err());
    assert!(WorkerWorkspace::prepare(&root, repo, "../escape").is_err());
}

#[test]
fn worker_slot_leases_are_exclusive_and_recycle() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("worktrees");
    let max = crate::infra::config::WorkerConfig::default().max_total;
    let take = || WorkerSlot::reserve(&root, max);
    let one = take().unwrap();
    let two = take().unwrap();
    assert_eq!((one.number, two.number), (1, 2));
    let _rest: Vec<_> = (3..=80).map(|_| take().unwrap()).collect();
    assert!(take().err().unwrap().contains("80"));
    assert!(
        WorkerSlot::reserve(&root, std::num::NonZeroU32::new(3).unwrap())
            .err()
            .unwrap()
            .contains('3')
    );
    // Hold a duplicate of the file description, as a forked child does before exec.
    let _inherited = one.lock.try_clone().unwrap();
    drop(one);
    assert_eq!(take().unwrap().number, 1);
}
