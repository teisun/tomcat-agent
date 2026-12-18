use super::*;
use crate::infra::platform::{canonicalize, multica::Resolution::*};
use processes::{Discovery, Kind, Process};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::{symlink, MetadataExt};

#[derive(Default)]
struct Fake {
    value: RefCell<String>,
    unloads: Cell<usize>,
    fail: Cell<bool>,
    foreign_job: Cell<bool>,
    replace_on_unload: Cell<bool>,
}

impl Session for Fake {
    fn current(&self) -> io::Result<String> {
        Ok(self.value.borrow().clone())
    }
    fn clear(&self) -> io::Result<()> {
        self.value.borrow_mut().clear();
        Ok(())
    }
    fn loaded_domain(&self, _: &Path) -> io::Result<Option<String>> {
        if self.foreign_job.get() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(Some("fixture".into()))
    }
    fn unload(&self, domain: &str, plist: &Path) -> io::Result<()> {
        assert_eq!(domain, "fixture");
        self.unloads.set(self.unloads.get() + 1);
        if self.replace_on_unload.get() {
            fs::write(plist, "replacement")?;
        }
        if self.fail.get() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

fn fixture() -> (tempfile::TempDir, PathBuf, Fake) {
    let dir = tempfile::Builder::new()
        .prefix("a b'&<>")
        .tempdir()
        .unwrap();
    let home = canonicalize(dir.path()).unwrap();
    let cli = user_bin_dir(&home).join("tomcat");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(&cli, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 17\n").unwrap();
    fs::set_permissions(cli, Permissions::from_mode(0o755)).unwrap();
    (dir, home, Fake::default())
}

fn snapshot(home: &Path, pinned: Option<PathBuf>) -> Discovery {
    Discovery {
        dirs: vec![user_bin_dir(home)],
        running: vec![Process {
            kind: Kind::Daemon,
            pinned,
            dirs: vec![user_bin_dir(home)],
        }],
    }
}

#[test]
fn both_routes_share_argv_and_exit_code_without_a_login_item() {
    let (_dir, home, session) = fixture();
    let entries = artifacts(&home).unwrap();
    let run = |a| configure(&home, &session, a, Ok(snapshot(&home, None)));
    assert!(matches!(
        run(Action::Status),
        Ok(Report::Mac { enabled: false, .. })
    ));
    assert!(!entries[1].path.parent().unwrap().exists());
    run(Action::Enable).unwrap();
    assert_eq!(entries[0].data, entries[1].data);
    for entry in &entries {
        assert!(entry.present().unwrap());
        let out = Command::new(&entry.path)
            .args(["acp", "--trust-all-tools", "a b"])
            .output()
            .unwrap();
        assert_eq!(out.stdout, b"compat\nkiro\nacp\n--trust-all-tools\na b\n");
        assert_eq!(out.status.code(), Some(17));
        let inode = fs::metadata(&entry.path).unwrap().ino();
        run(Action::Enable).unwrap();
        assert_eq!(fs::metadata(&entry.path).unwrap().ino(), inode);
        fs::remove_file(&entry.path).unwrap();
        assert!(matches!(run(Action::Status), Err(Error::RepairEntries)));
        assert!(!entry.path.exists());
        run(Action::Enable).unwrap();
        assert!(entry.present().unwrap());
    }
    assert!(!home.join("Library").exists());
    assert_eq!(session.unloads.get(), 0);
    assert_eq!(
        snapshot(&home, None).report(&entries).unwrap().daemon,
        [Ours]
    );
}

#[test]
fn migration_keeps_legacy_processes_working_even_after_disable_and_reenable() {
    let (_dir, home, session) = fixture();
    let entries = artifacts(&home).unwrap();
    let old = &entries[1];
    let plist = legacy_plist(&home, &old.path).unwrap();
    assert!(plist.data.contains("&amp;&lt;&gt;"));
    old.install().unwrap();
    plist.install().unwrap();
    session.value.replace(text(&old.path).unwrap().into());
    let run = |a| {
        configure(
            &home,
            &session,
            a,
            Ok(snapshot(&home, Some(old.path.clone()))),
        )
    };
    session.fail.set(true);
    assert!(matches!(run(Action::Enable), Err(Error::Migration)));
    assert!(entries.iter().all(|e| e.present().unwrap()));
    assert!(plist.present().unwrap());
    assert_eq!(session.current().unwrap(), text(&old.path).unwrap());
    session.fail.set(false);
    run(Action::Enable).unwrap();
    assert!(!plist.path.exists());
    assert!(session.current().unwrap().is_empty());
    assert_eq!(session.unloads.get(), 2);
    for _ in 0..2 {
        run(Action::Disable).unwrap();
        assert!(entries.iter().all(|e| !e.path.exists()));
    }
    let Report::Mac {
        processes: Ok(p), ..
    } = run(Action::Enable).unwrap()
    else {
        panic!()
    };
    assert_eq!(p.daemon, [Ours]);
    assert!(p.legacy_path);
    assert_eq!(session.unloads.get(), 2);
}

#[test]
fn preflight_rejects_shadowing_and_incomplete_information_before_any_write() {
    let (_dir, home, session) = fixture();
    let entries = artifacts(&home).unwrap();
    let old = &entries[1];
    let plist = legacy_plist(&home, &old.path).unwrap();
    plist.install().unwrap();
    session.value.replace(text(&old.path).unwrap().into());
    let run = |s| configure(&home, &session, Action::Enable, s);
    session.foreign_job.set(true);
    assert!(matches!(
        run(Ok(Discovery::default())),
        Err(Error::Conflict)
    ));
    session.foreign_job.set(false);
    let other = home.join("other");
    fs::create_dir(&other).unwrap();
    let real = other.join("kiro-cli");
    fs::write(&real, "real Kiro").unwrap();
    fs::set_permissions(&real, Permissions::from_mode(0o755)).unwrap();
    for pos in [0, 1] {
        let mut discovery = snapshot(&home, None);
        discovery.running[0].dirs.insert(pos, other.clone());
        assert!(matches!(run(Ok(discovery)), Err(Error::KiroConflict)));
    }
    assert!(matches!(
        run(Ok(Discovery {
            dirs: vec![other.clone()],
            running: vec![]
        })),
        Err(Error::KiroConflict)
    ));
    assert!(matches!(
        run(Ok(snapshot(&home, Some(real.clone())))),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        run(Err(io::ErrorKind::PermissionDenied.into())),
        Err(Error::Inspection)
    ));
    let mut invalid = snapshot(&home, None);
    invalid.dirs.push(real.clone()); // not a directory; not equivalent to ENOENT
    assert!(matches!(run(Ok(invalid)), Err(Error::Inspection)));
    symlink(&real, &entries[0].path).unwrap();
    assert!(matches!(
        run(Ok(Discovery::default())),
        Err(Error::KiroConflict)
    ));
    assert_eq!(fs::read_link(&entries[0].path).unwrap(), real);
    assert_eq!(fs::read_to_string(&real).unwrap(), "real Kiro");
    assert!(plist.present().unwrap() && !old.path.exists());
    assert_eq!(session.unloads.get(), 0);
    assert_eq!(session.current().unwrap(), text(&old.path).unwrap());
}

#[test]
fn resolution_uses_first_executable_but_never_falls_back_for_a_pinned_path() {
    let (_dir, home, session) = fixture();
    let entries = artifacts(&home).unwrap();
    configure(&home, &session, Action::Enable, Ok(Discovery::default())).unwrap();
    let other = home.join("kiro-cli");
    fs::write(&other, "other").unwrap();
    let mut d = snapshot(&home, None);
    d.running[0].dirs.insert(0, home.clone());
    d.running.push(Process {
        kind: Kind::Desktop,
        pinned: Some(home.join("missing")),
        dirs: vec![user_bin_dir(&home)],
    });
    let p = d.report(&entries).unwrap();
    assert_eq!(p.daemon, [Ours]);
    assert_eq!(p.desktop, [Missing]);
    fs::set_permissions(&other, Permissions::from_mode(0o755)).unwrap();
    assert_eq!(d.report(&entries).unwrap().daemon, [Other]);
    d.running[0].dirs.reverse();
    assert_eq!(d.report(&entries).unwrap().daemon, [Ours]);
}

#[test]
fn no_clobber_and_rollback_when_another_installation_wins() {
    let (_dir, home, session) = fixture();
    let entries = artifacts(&home).unwrap();
    let public = &entries[0];
    fs::write(&public.path, "external").unwrap(); // appeared after preflight
    assert!(publish(&entries, [false; 2]).is_err());
    assert!(!entries[1].path.exists());
    entries[1].install().unwrap();
    assert!(publish(&entries, [false, true]).is_err());
    assert!(entries[1].present().unwrap());
    session.value.replace("/external".into());
    configure(&home, &session, Action::Disable, Ok(Discovery::default())).unwrap();
    assert_eq!(session.current().unwrap(), "/external");
    assert!(!entries[1].path.exists());
    assert_eq!(fs::read_to_string(&public.path).unwrap(), "external");
}

#[test]
fn removal_rechecks_ownership_after_unloading_and_handles_interleaving() {
    let (_dir, home, session) = fixture();
    let entries = artifacts(&home).unwrap();
    let plist = legacy_plist(&home, &entries[1].path).unwrap();
    let run = |a| configure(&home, &session, a, Ok(Discovery::default()));
    entries[1].install().unwrap();
    plist.install().unwrap();
    session.replace_on_unload.set(true);
    assert!(matches!(run(Action::Enable), Err(Error::Migration)));
    assert_eq!(fs::read_to_string(&plist.path).unwrap(), "replacement");
    assert!(entries.iter().all(|e| e.present().unwrap()));
    run(Action::Disable).unwrap();
    assert_eq!(fs::read_to_string(&plist.path).unwrap(), "replacement");
    assert!(entries.iter().all(|e| !e.path.exists()));
    // A disable removed the old entry after a concurrent enable checked it.
    assert!(matches!(
        publish(&entries, [false, true]),
        Err(Error::RepairEntries)
    ));
    assert!(entries.iter().all(|e| !e.path.exists()));
}

#[test]
fn missing_cli_and_unowned_login_item_leave_files_alone() {
    let (_dir, home, session) = fixture();
    let entries = artifacts(&home).unwrap();
    let plist = legacy_plist(&home, &entries[1].path).unwrap();
    let run = || configure(&home, &session, Action::Enable, Ok(Discovery::default()));
    fs::remove_file(user_bin_dir(&home).join("tomcat")).unwrap();
    assert!(matches!(run(), Err(Error::MissingCli)));
    fs::create_dir_all(plist.path.parent().unwrap()).unwrap();
    fs::write(&plist.path, "not ours").unwrap();
    assert!(matches!(run(), Err(Error::Conflict)));
    assert_eq!(fs::read_to_string(&plist.path).unwrap(), "not ours");
    assert!(entries.iter().all(|e| !e.path.exists()));
}

#[test]
#[ignore = "driven by scripts/verify-multica-restart.py with a disposable HOME"]
fn install_multica_restart_fixture() {
    let home = PathBuf::from(std::env::var_os("TOMCAT_MULTICA_FIXTURE_HOME").unwrap());
    let base = canonicalize("/tmp").unwrap();
    let relative = home.strip_prefix(base).unwrap();
    assert_eq!(relative.components().count(), 3);
    assert!(text(relative).unwrap().starts_with("mt-"));
    assert!(relative.ends_with("home") && canonicalize(&home).unwrap() == home);
    assert!(home.join(".multica-restart-fixture").is_file());
    let mut discovery = snapshot(&home, None);
    discovery.running[0].dirs = std::env::split_paths(&std::env::var_os("PATH").unwrap()).collect();
    configure(&home, &Fake::default(), Action::Enable, Ok(discovery)).unwrap();
}
