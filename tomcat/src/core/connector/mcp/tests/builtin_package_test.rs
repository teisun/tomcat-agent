use super::*;
use crate::core::connector::mcp::builtin::{materialize_default_mcp_json, PLAYWRIGHT};
use crate::core::connector::mcp::manager::{McpManager, ServerState};
use crate::AppConfig;

// Real Node and stdio, but npm is local and cannot fetch a package. Exercise
// Windows .cmd resolution and spaces without mutating the process environment.
struct Fixture {
    root: tempfile::TempDir,
    cfg: AppConfig,
    pkg: Package,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("MCP fixture ")
            .tempdir()
            .unwrap();
        let bin = root.path();
        let mut cfg = AppConfig::default();
        cfg.storage.work_dir = Some(bin.to_string_lossy().into_owned());
        materialize_default_mcp_json(&cfg).unwrap();
        let npm = bin.join(if cfg!(windows) { "npm.cmd" } else { "npm" });
        #[cfg(windows)]
        fs::write(&npm, "@node \"%~dp0install.cjs\" %*\r\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(
                &npm,
                "#!/bin/sh\nexec node \"$(dirname \"$0\")/install.cjs\" \"$@\"\n",
            )
            .unwrap();
            fs::set_permissions(&npm, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp/fake_stdio_server.mjs");
        let cli = format!(
            r#"try {{ require('./required.cjs'); }} catch {{ process.exit(11); }}
if (process.env.npm_config_fixture || process.env.TEST_SECRET) process.exit(12);
if (process.argv.includes('--version')) console.log('Version {}');
else if (process.argv.slice(2).join(' ') !== '--headless') process.exit(13);
else import({:?});"#,
            PLAYWRIGHT.version,
            reqwest::Url::from_file_path(server).unwrap().as_str()
        );
        fs::write(bin.join("install.cjs"), format!(r#"
const fs = require('node:fs');
const path = require('node:path');
const file = name => path.join(__dirname, name);
if (process.argv.slice(2).join(' ') !== 'ci --ignore-scripts --no-audit --no-fund' ||
    process.env.TEST_SECRET || process.env.npm_config_fixture !== 'yes' || process.env.HTTPS_PROXY !== 'fixture') process.exit(10);
fs.appendFileSync(file('installs'), 'x');
if (fs.existsSync(file('fail'))) {{
  process.stderr.write('x'.repeat(256 * 1024) + '\nold diagnostic\n');
  process.stderr.write('npm error code ETIMEDOUT\nhttps://user:private@example.test/path\nE_FIXTURE registry down\n', () => process.exit(1));
}} else if (fs.existsSync(file('hang'))) {{
  require('node:child_process').spawn(process.execPath, ['-e', 'setTimeout(()=>require("node:fs").writeFileSync(process.argv[1], "orphan"), 700)', file('orphan')]);
  fs.writeFileSync(file('started'), 'yes');
  setInterval(()=>{{}}, 1000);
}} else {{
  const cli = {:?};
  fs.mkdirSync(path.dirname(cli), {{recursive:true}});
  fs.writeFileSync(cli, {:?});
  if (!fs.existsSync(file('bad'))) fs.writeFileSync(path.join(path.dirname(cli), 'required.cjs'), '');
}}
"#, PLAYWRIGHT.entry, cli)).unwrap();
        let mut values = std::collections::BTreeMap::new();
        for &key in crate::infra::platform::CHILD_STARTUP_ENV_VARS {
            if let Ok(value) = std::env::var(key) {
                values.insert(key.into(), value);
            }
        }
        let path = std::env::var_os("PATH").unwrap();
        let path = std::env::join_paths(
            std::iter::once(bin.to_owned()).chain(std::env::split_paths(&path)),
        )
        .unwrap();
        values.insert("PATH".into(), path.to_string_lossy().into_owned());
        values.insert("npm_config_fixture".into(), "yes".into());
        values.insert("HTTPS_PROXY".into(), "fixture".into());
        values.insert("TEST_SECRET".into(), "private".into());
        let env = Arc::new(EnvironmentSnapshot::from_values(values).unwrap());
        let pkg = Package::new(&PLAYWRIGHT, &bin.join("cache"), Some(env));
        Self { root, cfg, pkg }
    }
    fn manager(&self) -> Arc<McpManager> {
        McpManager::new_with_environment(&self.cfg, None, self.pkg.environment.clone()).unwrap()
    }
    fn count(&self) -> usize {
        fs::read(self.root.path().join("installs")).unwrap().len()
    }
}

#[tokio::test]
async fn cold_race_warm_reload_and_deep_damage_share_one_publication() {
    let f = Fixture::new();
    let old = fs::read(f.root.path().join("mcp.json")).unwrap();
    let stale = f.pkg.target.with_extension("tmp-old");
    fs::create_dir_all(&stale).unwrap();
    let (a, b) = (f.manager(), f.manager());
    let (x, y) = tokio::join!(
        a.connect_server("playwright"),
        b.connect_server("playwright")
    );
    x.unwrap();
    y.unwrap();
    assert_eq!(f.count(), 1);
    assert!(!stale.exists());
    assert!(f.pkg.ready());
    assert_eq!(a.statuses()[0].state, ServerState::Ready);
    fs::remove_file(f.pkg.entry().with_file_name("required.cjs")).unwrap();
    let (x, y) = tokio::join!(
        a.reconnect_server("playwright"),
        b.reconnect_server("playwright")
    );
    x.unwrap();
    y.unwrap();
    assert_eq!(f.count(), 2);
    fs::remove_file(f.pkg.entry()).unwrap();
    a.reconnect_server("playwright").await.unwrap();
    assert_eq!(f.count(), 3);
    // No time even for a probe. A hot launch must use metadata only.
    f.pkg
        .prepare(false, &CancellationToken::new(), Instant::now(), || {
            panic!("warm path must not reserve installation")
        })
        .await
        .unwrap();
    let receipt = a.request_reconnect("playwright").unwrap();
    assert!(receipt.recovery_timeout_ms <= 111_250);
    a.connect_server("playwright").await.unwrap();
    assert_eq!(a.statuses()[0].attempt, 1);
    assert_eq!(f.count(), 3);
    assert_eq!(fs::read(f.root.path().join("mcp.json")).unwrap(), old);
    assert_eq!(
        a.configured_server("playwright").unwrap().config.command,
        "npx"
    );
}

#[tokio::test]
async fn old_node_is_not_mistaken_for_damage_to_the_published_package() {
    let f = Fixture::new();
    let m = f.manager();
    m.connect_server("playwright").await.unwrap();
    let id = f.pkg.installation_id();
    // Pretend the controlling window now resolves an older runtime.
    #[cfg(windows)]
    fs::write(f.root.path().join("node.cmd"), "@echo v18.20.0\r\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let node = f.root.path().join("node");
        fs::write(&node, "#!/bin/sh\necho v18.20.0\n").unwrap();
        fs::set_permissions(node, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let err = f
        .pkg
        .prepare(
            true,
            &CancellationToken::new(),
            Instant::now() + INSTALL_TIMEOUT,
            || panic!("must not reinstall on an unsupported runtime"),
        )
        .await
        .unwrap_err();
    assert_eq!(err.phase, "prepare_failed");
    assert_eq!(f.pkg.installation_id(), id);
    assert_eq!(f.count(), 1);
}

#[tokio::test]
async fn failed_install_reports_only_bounded_safe_diagnostics() {
    let f = Fixture::new();
    fs::write(f.root.path().join("fail"), "").unwrap();
    let manager = f.manager();
    let error = manager
        .connect_server("playwright")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("E_FIXTURE registry down"), "{error}");
    assert!(error.contains("ETIMEDOUT"), "{error}");
    for hidden in ["old diagnostic", "private", "example.test", "TEST_SECRET"] {
        assert!(!error.contains(hidden));
    }
    assert!(!f.pkg.target.exists());
    assert_eq!(f.count(), 1);
}

#[tokio::test]
async fn failed_validation_publishes_nothing_and_reload_retries_once() {
    let f = Fixture::new();
    let bad = f.root.path().join("bad");
    fs::write(&bad, "").unwrap();
    let manager = f.manager();
    assert!(manager.connect_server("playwright").await.is_err());
    assert!(!f.pkg.target.exists());
    assert_eq!(manager.statuses()[0].attempt, 0);
    assert!(manager.connect_server("playwright").await.is_err());
    assert_eq!(f.count(), 1);
    fs::remove_file(bad).unwrap();
    manager.test_server("playwright").await.unwrap();
    assert_eq!(f.count(), 2);
    assert_eq!(manager.statuses()[0].attempt, 1);
}

#[tokio::test]
async fn removal_cancels_installer_and_descendants_before_unlocking() {
    let f = Fixture::new();
    let root = f.root.path();
    fs::write(root.join("hang"), "").unwrap();
    let a = f.manager();
    let first = a.request_reconnect("playwright").unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !root.join("started").exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let second = a.request_reconnect("playwright").unwrap();
    assert_eq!(first.generation, second.generation);
    assert!(second.recovery_timeout_ms > 120_000);
    let state = a.statuses().remove(0);
    assert_eq!(state.attempt, 0);
    assert_eq!(state.recovery.unwrap().phase, "preparing");
    fs::write(root.join("mcp.json"), "{}").unwrap();
    a.reload_configuration(&f.cfg).unwrap();
    let cancel = CancellationToken::new();
    let check = Preparation {
        package: &f.pkg,
        cancel: &cancel,
        deadline: Instant::now() + Duration::from_secs(5),
    };
    let _guard = check.lock().await.unwrap();
    sleep(Duration::from_millis(950)).await;
    assert!(!root.join("orphan").exists());
    assert!(!f.pkg.target.exists());
    assert!(a.statuses().is_empty());
    assert_eq!(f.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn waiting_for_install_lock_has_its_own_deadline() {
    let f = Fixture::new();
    fs::create_dir_all(f.pkg.target.parent().unwrap()).unwrap();
    let cancel = CancellationToken::new();
    let deadline = Instant::now() + INSTALL_TIMEOUT;
    let check = Preparation {
        package: &f.pkg,
        cancel: &cancel,
        deadline,
    };
    let _guard = check.lock().await.unwrap();
    let err = f
        .pkg
        .prepare(false, &cancel, deadline, || Ok(deadline))
        .await
        .unwrap_err();
    assert_eq!(err.phase, "prepare_timeout");
    assert_eq!(Instant::now(), deadline);
    assert!(!f.pkg.ready());
}
