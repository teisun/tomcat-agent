use super::*;
use crate::infra::platform::canonicalize;

const EXE: &[u8] = b"fixture launch code";

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("tomcat 中文 & % ")
        .tempdir()
        .unwrap();
    let home = canonicalize(dir.path()).unwrap();
    fs::create_dir_all(user_bin_dir(&home)).unwrap();
    fs::write(user_bin_dir(&home).join("tomcat.exe"), b"version 1").unwrap();
    (dir, home)
}

#[test]
fn configure_once_preserves_kiro_and_follows_user_cli_upgrades() {
    let (_dir, home) = fixture();
    let kiro = user_bin_dir(&home).join("kiro-cli.exe");
    fs::write(&kiro, b"real").unwrap();
    let entry = entry_path(&home, Sha256::digest(EXE));
    let path = entry.to_str().unwrap();
    assert!(!configure(&home, EXE, Action::Status, None, |_| panic!()).unwrap());
    assert!(!entry.parent().unwrap().exists());
    assert!(configure(&home, EXE, Action::Enable, None, |v| {
        assert_eq!(v, Some(path));
        assert_eq!(fs::read(&entry).unwrap(), EXE);
        Ok(())
    })
    .unwrap());
    fs::write(user_bin_dir(&home).join("tomcat.exe"), b"version 2").unwrap();
    for action in [Action::Enable, Action::Status] {
        assert!(configure(&home, b"new launcher", action, Some(path), |_| panic!()).unwrap());
    }
    assert!(
        !configure(&home, b"new launcher", Action::Disable, Some(path), |v| {
            assert_eq!(v, None);
            Ok(())
        })
        .unwrap()
    );
    assert!(!entry.exists());
    assert!(!configure(&home, EXE, Action::Disable, None, |_| panic!()).unwrap());
    assert_eq!(fs::read(&kiro).unwrap(), b"real");
}

#[test]
fn never_overwrite_other_paths_or_modified_launchers() {
    let (_dir, home) = fixture();
    let entry = entry_path(&home, Sha256::digest(EXE));
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    fs::write(&entry, b"different bytes").unwrap();
    for saved in ["", "C:\\tools\\kiro.exe", entry.to_str().unwrap()] {
        for action in [Action::Enable, Action::Status, Action::Disable] {
            assert!(matches!(
                configure(&home, EXE, action, Some(saved), |_| panic!()),
                Err(Error::Conflict)
            ));
        }
    }
    assert!(matches!(
        configure(&home, EXE, Action::Enable, None, |_| panic!()),
        Err(Error::Conflict)
    ));
    assert_eq!(fs::read(entry).unwrap(), b"different bytes");
}

#[test]
fn failed_publish_rolls_back_only_new_files_and_missing_entries_can_be_repaired() {
    let (_dir, home) = fixture();
    let entry = entry_path(&home, Sha256::digest(EXE));
    let saved = entry.to_str();
    assert!(matches!(
        configure(&home, EXE, Action::Status, saved, |_| panic!()),
        Err(Error::Incomplete)
    ));
    assert!(configure(&home, EXE, Action::Enable, None, |_| Err(Error::Conflict)).is_err());
    assert!(!entry.exists());
    assert!(configure(&home, EXE, Action::Enable, saved, |v| {
        assert_eq!(v, saved);
        Ok(())
    })
    .unwrap());
    assert!(configure(&home, EXE, Action::Disable, saved, |_| Err(Error::Conflict)).is_err());
    assert!(entry.exists());
    fs::remove_file(user_bin_dir(&home).join("tomcat.exe")).unwrap();
    assert!(matches!(
        configure(&home, EXE, Action::Enable, saved, |_| panic!()),
        Err(Error::MissingCli)
    ));
    assert!(!configure(&home, EXE, Action::Disable, saved, |_| Ok(())).unwrap());
}
