use super::*;
use crate::infra::platform::user_bin_dir;
use std::{cell::Cell, fs};

#[test]
fn windows_registry_uses_only_isolated_keys_preserving_path_and_foreign_values() {
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.0);
        }
    }
    let key = Cleanup(format!(
        r"Software\TomcatMulticaTest-{}",
        uuid::Uuid::new_v4()
    ));
    let user = format!(r"{}\User", key.0);
    let system = format!(r"{}\System", key.0);
    let root = tempfile::tempdir().unwrap();
    let home = canonicalize(root.path()).unwrap();
    fs::create_dir_all(user_bin_dir(&home)).unwrap();
    fs::write(user_bin_dir(&home).join("tomcat.exe"), b"mock").unwrap();
    let notifications = Cell::new(0);
    let act = |action| {
        apply(&home, action, &user, CURRENT_USER, &system, || {
            notifications.set(notifications.get() + 1)
        })
    };
    assert!(!act(Action::Status).unwrap());
    assert!(CURRENT_USER.open(&user).is_err());
    let u = CURRENT_USER.create(&user).unwrap();
    let s = CURRENT_USER.create(&system).unwrap();
    u.set_expand_string("Path", r"%USERPROFILE%\bin").unwrap();
    s.set_string(KEY, "foreign").unwrap();
    assert!(matches!(act(Action::Enable), Err(Error::Conflict)));
    s.remove_value(KEY).unwrap();
    u.set_expand_string(KEY, "foreign").unwrap();
    assert!(matches!(act(Action::Disable), Err(Error::Conflict)));
    assert_eq!(u.get_string(KEY).unwrap(), "foreign");
    u.remove_value(KEY).unwrap();
    assert!(act(Action::Enable).unwrap());
    assert!(act(Action::Enable).unwrap());
    let saved = u.get_string(KEY).unwrap();
    assert_eq!(fs::read(&saved).unwrap(), LAUNCHER);
    assert!(act(Action::Status).unwrap());
    assert!(!act(Action::Disable).unwrap());
    assert!(!Path::new(&saved).exists());
    assert!(read(CURRENT_USER, &user).unwrap().is_none());
    assert_eq!(notifications.get(), 2);
    assert_eq!(u.get_type("Path").unwrap(), Type::ExpandString);
    assert_eq!(u.get_string("Path").unwrap(), r"%USERPROFILE%\bin");
}
