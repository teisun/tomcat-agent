use super::*;
use processes::{classify, Kind::*};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Fake {
    value: RefCell<String>,
    changes: Cell<usize>,
    fail: Cell<bool>,
}
impl Session for Fake {
    fn current(&self) -> io::Result<String> {
        Ok(self.value.borrow().clone())
    }
    fn set(&self, value: Option<&str>) -> io::Result<()> {
        if self.fail.get() {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        *self.value.borrow_mut() = value.unwrap_or_default().into();
        self.changes.set(self.changes.get() + 1);
        Ok(())
    }
    fn unload(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
}

fn fixture() -> (tempfile::TempDir, PathBuf, Fake) {
    let dir = tempfile::Builder::new()
        .prefix("a b'&<>")
        .tempdir()
        .unwrap();
    let home = crate::infra::platform::canonicalize(dir.path()).unwrap();
    let cli = user_bin_dir(&home).join("tomcat");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(&cli, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
    fs::set_permissions(cli, Permissions::from_mode(0o755)).unwrap();
    (dir, home, Fake::default())
}

#[test]
fn enable_repair_and_disable_leave_kiro_alone() {
    let (_dir, home, session) = fixture();
    let (entry, plist) = artifacts(&home).unwrap();
    let kiro = user_bin_dir(&home).join("kiro-cli");
    assert_eq!(configure(&home, &session, Action::Status).unwrap(), None);
    assert!(!entry.path.parent().unwrap().exists());
    configure(&home, &session, Action::Enable).unwrap();
    assert!(!kiro.exists());
    fs::write(&kiro, "real Kiro").unwrap();
    let expected = format!(
        "#!/bin/sh\nexec '{}/.local/bin/tomcat' compat kiro \"$@\"\n",
        home.display().to_string().replace('\'', "'\\''")
    );
    assert_eq!(fs::read_to_string(&entry.path).unwrap(), expected);
    let out = Command::new(&entry.path)
        .args(["acp", "--trust-all-tools", "a b"])
        .output()
        .unwrap();
    assert_eq!(out.stdout, b"compat\nkiro\nacp\n--trust-all-tools\na b\n");
    assert!(fs::read_to_string(&plist.path)
        .unwrap()
        .contains("&amp;&lt;&gt;"));
    assert!(Command::new("/usr/bin/plutil")
        .arg("-lint")
        .arg(&plist.path)
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(
        configure(&home, &session, Action::Status).unwrap(),
        Some(entry.path.clone())
    );
    configure(&home, &session, Action::Enable).unwrap();
    fs::remove_file(&entry.path).unwrap();
    assert!(matches!(
        configure(&home, &session, Action::Status),
        Err(Error::Incomplete)
    ));
    configure(&home, &session, Action::Enable).unwrap();
    assert!(entry.present().unwrap());
    for _ in 0..2 {
        configure(&home, &session, Action::Disable).unwrap();
    }
    assert_eq!(session.changes.get(), 2);
    assert!(!entry.path.exists() && !plist.path.exists());
    assert_eq!(fs::read_to_string(kiro).unwrap(), "real Kiro");
}

#[test]
fn missing_cli_conflict_and_failure_do_not_publish_or_overwrite() {
    let (_dir, home, session) = fixture();
    let (entry, plist) = artifacts(&home).unwrap();
    session.fail.set(true);
    assert!(configure(&home, &session, Action::Enable).is_err());
    assert!(!entry.path.exists() && !plist.path.exists());
    session.fail.set(false);
    *session.value.borrow_mut() = "/other".into();
    assert!(matches!(
        configure(&home, &session, Action::Enable),
        Err(Error::Conflict)
    ));
    assert!(!entry.path.exists() && !plist.path.exists());
    session.value.borrow_mut().clear();
    configure(&home, &session, Action::Enable).unwrap();
    fs::write(&plist.path, "not ours").unwrap();
    assert!(matches!(
        configure(&home, &session, Action::Disable),
        Err(Error::Conflict)
    ));
    assert_eq!(fs::read_to_string(&plist.path).unwrap(), "not ours");
    fs::remove_file(&plist.path).unwrap();
    configure(&home, &session, Action::Disable).unwrap();
    fs::remove_file(user_bin_dir(&home).join("tomcat")).unwrap();
    assert!(matches!(
        configure(&home, &session, Action::Enable),
        Err(Error::MissingCli)
    ));
    assert!(!entry.path.exists() && !plist.path.exists());
}

#[test]
fn both_processes_must_match_the_expected_setting() {
    let target = Some(&b"/a b/kiro-acp"[..]);
    let empty = classify(target, []);
    assert_eq!(empty.desktop + empty.daemon, 0);
    assert!(!classify(target, [(Desktop, target)]).stale);
    assert!(classify(target, [(Desktop, target), (Daemon, None)]).stale);
    assert!(classify(target, [(Desktop, None), (Daemon, target)]).stale);
    assert!(!classify(target, [(Desktop, target), (Daemon, target)]).stale);
    assert!(classify(None, [(Daemon, target)]).stale);
    assert!(!classify(None, [(Daemon, None)]).stale);
}
