mod common;

use serial_test::serial;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn canonicalize_for_compare(path: &Path) -> PathBuf {
    tomcat::infra::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn parse_shell_array(script: &str, name: &str) -> Vec<String> {
    let start = script
        .find(&format!("{name}=("))
        .unwrap_or_else(|| panic!("missing shell array {name}"));
    let tail = &script[start..];
    let open = tail.find('(').expect("array open paren");
    let close = tail[open + 1..]
        .find("\n)")
        .map(|idx| open + 1 + idx)
        .expect("array close paren");
    tail[open + 1..close]
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            line.split('#')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

fn read_test_groups() -> String {
    std::fs::read_to_string(repo_root().join("scripts/test-groups.sh"))
        .expect("read scripts/test-groups.sh")
}

fn read_nextest_config() -> toml::Value {
    toml::from_str(
        &std::fs::read_to_string(repo_root().join(".config/nextest.toml"))
            .expect("read .config/nextest.toml"),
    )
    .expect("parse nextest config")
}

fn profile_default_filter(config: &toml::Value) -> &str {
    config["profile"]["default"]["default-filter"]
        .as_str()
        .expect("profile.default.default-filter should be a string")
}

fn profile_real_llm_filter(config: &toml::Value) -> &str {
    config["profile"]["real-llm"]["default-filter"]
        .as_str()
        .expect("profile.real-llm.default-filter should be a string")
}

#[test]
#[serial(env_lock)]
fn temp_home_guard_switches_and_restores_home() {
    let original_home = std::env::var_os("HOME");
    let temp_home = {
        let guard = common::TempHomeGuard::new();
        let temp_home = guard.home_path().to_path_buf();
        let temp_dot_tomcat = canonicalize_for_compare(&guard.dot_tomcat_path());
        assert_eq!(
            std::env::var_os("HOME").as_deref(),
            Some(temp_home.as_os_str()),
            "guard 存活期间 HOME 应指向临时目录"
        );
        assert!(
            guard.dot_tomcat_path().join("plans").is_dir(),
            "TempHomeGuard 应预建 ~/.tomcat/plans"
        );
        assert!(
            guard.dot_tomcat_path().join("temp").is_dir(),
            "TempHomeGuard 应预建 ~/.tomcat/temp"
        );
        let workdir = common::dot_tomcat_e2e_workdir("temp_home_guard");
        assert!(
            canonicalize_for_compare(&workdir).starts_with(temp_dot_tomcat.join("temp")),
            "dot_tomcat_e2e_workdir 应落在临时 HOME/.tomcat/temp 下，实际：{}",
            workdir.display()
        );
        temp_home
    };
    assert_eq!(
        std::env::var_os("HOME"),
        original_home,
        "guard Drop 后 HOME 应恢复原值"
    );
    if let Some(home) = original_home {
        assert_ne!(PathBuf::from(home), temp_home);
    }
}

#[test]
#[serial(env_lock)]
fn temp_home_guard_keeps_multiple_workdirs_isolated_under_same_temp_home() {
    let guard = common::TempHomeGuard::new();
    let first = common::dot_tomcat_e2e_workdir("first");
    let second = common::dot_tomcat_e2e_workdir("second");
    let expected_root = canonicalize_for_compare(&guard.dot_tomcat_path()).join("temp");
    assert!(canonicalize_for_compare(&first).starts_with(&expected_root));
    assert!(canonicalize_for_compare(&second).starts_with(&expected_root));
    assert_ne!(first, second, "每次调用都应生成新的唯一 workdir");
}

#[test]
fn every_integration_binary_has_one_explicit_classification() {
    let groups = read_test_groups();
    let mut classified = BTreeSet::new();
    for group in ["PARALLEL", "SERIAL", "FEATURE", "REAL_LLM", "MANUAL"] {
        for binary in parse_shell_array(&groups, &format!("TOMCAT_INTEGRATION_{group}_TESTS")) {
            assert!(
                classified.insert(binary.clone()),
                "duplicate classification: {binary}"
            );
        }
    }
    let actual: BTreeSet<String> = std::fs::read_dir(repo_root().join("tests"))
        .unwrap()
        .map(Result::unwrap)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        classified, actual,
        "new test binaries must be classified, including manual/feature targets"
    );
    let config = read_nextest_config();
    let offline = profile_default_filter(&config);
    for binary in parse_shell_array(&groups, "TOMCAT_INTEGRATION_MANUAL_TESTS") {
        assert!(
            offline.contains(&format!("binary({binary})")),
            "manual target in default: {binary}"
        );
        assert!(
            !profile_real_llm_filter(&config).contains(&format!("binary({binary})")),
            "manual target must not be presented as ordinary live coverage: {binary}"
        );
    }
    for case in parse_shell_array(&groups, "TOMCAT_INTEGRATION_MANUAL_CASES") {
        let (binary, name) = case.split_once("::").unwrap();
        let source =
            std::fs::read_to_string(repo_root().join(format!("tests/{binary}.rs"))).unwrap();
        assert!(
            source.contains(&format!("fn {name}(")),
            "missing manual case: {case}"
        );
        assert!(
            offline.contains(name),
            "manual case absent from offline exclusion: {case}"
        );
    }
    let runner =
        std::fs::read_to_string(repo_root().join("scripts/run-integration-tests.sh")).unwrap();
    assert!(runner.contains("${TOMCAT_INTEGRATION_FEATURE_TESTS[@]}"));
    assert!(runner.contains("--features test-streamable-http-server"));
}

#[test]
fn missing_live_credentials_is_not_a_successful_skip() {
    for target in [
        "",
        "openai/gpt-6.1-sol",
        "gpt-5.4_litellm-sunmi",
        common::FCODEX_TEST_DEFAULT_MODEL,
    ] {
        let effective = if target.is_empty() {
            common::OPENAI_TEST_DEFAULT_MODEL
        } else {
            target
        };
        // The gate script is bash; Unix `sh` may be dash, and on Windows the only bash we
        // may launch is Git Bash (System32\bash.exe is WSL).
        #[cfg(unix)]
        let bash = PathBuf::from("bash");
        #[cfg(windows)]
        let bash = tomcat::infra::posix_shell().unwrap();
        let output = std::process::Command::new(bash)
            .arg(repo_root().join("scripts/run-integration-tests.sh"))
            .arg("integration-openai-responses-wire")
            .env("TOMCAT_E2E_OPENAI_TARGET", target)
            .env_remove("OPENAI_API_KEY")
            .env_remove("LITELLM_SUNMI_API_KEY")
            .env_remove("FCODEX_OPENAI_API_KEY")
            .env_remove(common::openai_test_api_key_env_for_model(effective))
            .output()
            .expect("run preflight without credentials");
        assert_eq!(output.status.code(), Some(2));
        let log = String::from_utf8_lossy(&output.stdout);
        assert!(
            log.contains(common::openai_test_api_key_env_for_model(effective)),
            "{log}"
        );
    }
}

#[test]
#[cfg(unix)]
fn live_gate_preflights_both_selected_target_and_fixed_delivery_credentials() {
    use std::os::unix::fs::PermissionsExt;
    for (target_key, delivery_key) in [(true, false), (false, true), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let log = dir.path().join("cargo-calls");
        let cargo = bin.join("cargo");
        // Record dispatch only: preflight must never contact a real provider.
        std::fs::write(
            &cargo,
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$TOMCAT_GATE_CARGO_LOG\"\nprintf '%s\\n' \"NO_PROXY=$NO_PROXY\" \"no_proxy=$no_proxy\" \"HTTP_PROXY=$HTTP_PROXY\" \"TOMCAT_AGENT_ACTIVE=$TOMCAT_AGENT_ACTIVE\" >> \"$TOMCAT_GATE_CARGO_LOG\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut paths = vec![bin];
        paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let mut cmd = std::process::Command::new("bash");
        cmd.arg(repo_root().join("scripts/run-integration-tests.sh"))
            .arg("integration-real-llm")
            .env("HOME", dir.path())
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env("TOMCAT_GATE_CARGO_LOG", &log)
            .env("TOMCAT_AGENT_ACTIVE", "1")
            .env("NO_PROXY", "existing.example")
            .env("no_proxy", "other.example")
            .env("HTTP_PROXY", "http://proxy.invalid:9000")
            .env("TOMCAT_E2E_OPENAI_TARGET", "gpt-5.6")
            .env_remove("OPENAI_API_KEY")
            .env_remove(common::NICKMJIANG_TEST_API_KEY_ENV);
        if target_key {
            cmd.env("OPENAI_API_KEY", "selected-target-stub");
        }
        if delivery_key {
            cmd.env(common::NICKMJIANG_TEST_API_KEY_ENV, "fixed-delivery-stub");
        }
        let output = cmd.output().expect("run isolated gate preflight");
        if target_key && delivery_key {
            assert!(output.status.success(), "{output:?}");
            let dispatch = std::fs::read_to_string(log).unwrap();
            assert!(dispatch.contains("nextest run --profile real-llm"));
            assert!(dispatch.contains("NO_PROXY=existing.example,127.0.0.1,localhost,::1"));
            assert!(dispatch.contains("no_proxy=other.example,127.0.0.1,localhost,::1"));
            assert!(dispatch.contains("HTTP_PROXY=http://proxy.invalid:9000"));
            assert!(dispatch.contains("TOMCAT_AGENT_ACTIVE=1"), "{dispatch}");
        } else {
            assert_eq!(output.status.code(), Some(2), "{output:?}");
            let missing = if target_key {
                common::NICKMJIANG_TEST_API_KEY_ENV
            } else {
                "OPENAI_API_KEY"
            };
            assert!(String::from_utf8_lossy(&output.stderr).contains(missing));
            assert!(
                !log.exists(),
                "missing credentials must prevent test dispatch"
            );
        }
    }
}

#[test]
fn promoted_parallel_and_nextest_real_llm_filters_stay_in_sync() {
    let groups = read_test_groups();
    let parallel = parse_shell_array(&groups, "TOMCAT_INTEGRATION_PARALLEL_TESTS");
    let serial = parse_shell_array(&groups, "TOMCAT_INTEGRATION_SERIAL_TESTS");
    let real_llm = parse_shell_array(&groups, "TOMCAT_INTEGRATION_REAL_LLM_TESTS");
    let real_llm_cli = parse_shell_array(&groups, "TOMCAT_INTEGRATION_REAL_LLM_CLI_TESTS");
    let config = read_nextest_config();
    let default_filter = profile_default_filter(&config);
    let real_llm_filter = profile_real_llm_filter(&config);

    let promoted_from_old_serial = [
        "cli_tests",
        "checkpoint_cli_e2e",
        "resume_hydration_cli_e2e",
        "quickjs_e2e_tests",
        "long_lived_vm_tests",
        "hostcall_tests",
        "primitives_tools_tests",
        "tool_catalog_doc",
        "serve_schema_fixture",
    ];
    let parallel_set = parallel.iter().cloned().collect::<BTreeSet<_>>();
    for binary in promoted_from_old_serial {
        assert!(
            parallel_set.contains(binary),
            "默认并行组应包含原串行 binary `{binary}`"
        );
    }
    assert_eq!(
        serial,
        [
            "project_trust_cli_tests",
            "serve_multi_session",
            "serve_ask_question_tests",
            "serve_robustness_tests",
            "data_dir_forward_compat_tests",
            "serve_stdio_e2e",
            "serve_shared_e2e",
            "acp_stdio_e2e",
            "acp_observer_e2e",
            "serve_rewind_and_resend",
            "worker_parallel_e2e",
            "worker_quota_e2e",
        ],
        "process-heavy stdio binaries need one concurrent Serve child family",
    );
    let serial_override = config["profile"]["default"]["overrides"]
        .as_array()
        .and_then(|overrides| {
            overrides
                .iter()
                .find(|override_config| override_config["test-group"].as_str() == Some("serial"))
        })
        .expect("default profile must assign serial binaries to the serial test group");
    let serial_filter = serial_override["filter"]
        .as_str()
        .expect("serial override filter should be a string");
    for binary in &serial {
        assert!(
            serial_filter.contains(&format!("binary({binary})")),
            "serial binary missing from default profile override: {binary}",
        );
    }
    assert!(
        !real_llm_cli.is_empty(),
        "live CLI inventory must not be empty"
    );
    let cli_source = std::fs::read_to_string(repo_root().join("tests/cli_tests.rs")).unwrap();
    for name in &real_llm_cli {
        assert!(
            cli_source.contains(&format!("fn {name}(")),
            "unknown live CLI case: {name}"
        );
        if !name.ends_with("_real_llm_cli") {
            assert!(
                default_filter.contains(name) && real_llm_filter.contains(name),
                "live CLI case absent from one filter: {name}"
            );
        }
    }

    for binary in &real_llm {
        let needle = format!("binary({binary})");
        assert!(
            default_filter.contains(&needle),
            "default filter 应排除显式 real-llm binary `{binary}`"
        );
        assert!(
            real_llm_filter.contains(&needle),
            "real-llm profile 应包含显式 real-llm binary `{binary}`"
        );
    }
    assert!(
        default_filter.contains("test(/_real_llm_cli$/)"),
        "default filter 应排除 cli_tests 里的 *_real_llm_cli 慢用例"
    );
    assert!(
        real_llm_filter.contains("test(/_real_llm_cli$/)"),
        "real-llm profile 应包含 cli_tests 里的 *_real_llm_cli 慢用例"
    );

    assert_eq!(
        config["test-groups"]["serial"]["max-threads"].as_integer(),
        Some(1),
        "serial 兜底组必须保持 max-threads=1"
    );
    assert_eq!(
        config["profile"]["default"]["test-threads"].as_integer(),
        Some(4),
        "默认 nextest profile 应固定为 4 并发，避免按 CPU 满开导致门禁抖动"
    );
    assert_eq!(
        config["test-groups"]["real-llm"]["max-threads"].as_integer(),
        Some(2),
        "real-llm profile 应限制为 max-threads=2"
    );
    assert_eq!(
        config["profile"]["real-llm"]["overrides"][0]["test-group"].as_str(),
        Some("real-llm"),
        "real-llm profile 的 override 应绑定到 real-llm test-group"
    );
}
