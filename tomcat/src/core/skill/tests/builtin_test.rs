use super::{materialize_builtin_skills, BUILTIN_SKILL_FILES};
use crate::core::skill::{discover, load_skill_payload, skill_roots, SkillSource};
use crate::core::tools::primitive::PrimitiveExecutor;
use crate::infra::error::AppError;
use crate::AppConfig;

fn embedded(path: &str) -> Option<&'static [u8]> {
    BUILTIN_SKILL_FILES
        .iter()
        .find(|(relative, _)| *relative == path)
        .map(|(_, contents)| *contents)
}

fn embedded_text(path: &str) -> &'static str {
    std::str::from_utf8(embedded(path).unwrap_or_else(|| panic!("embedded {path}")))
        .unwrap_or_else(|_| panic!("embedded {path} is UTF-8"))
}

struct SkillFilePrimitive;

#[async_trait::async_trait]
impl PrimitiveExecutor for SkillFilePrimitive {
    async fn read_file(&self, path: &str, _plugin_id: &str) -> Result<String, AppError> {
        std::fs::read_to_string(path).map_err(AppError::Io)
    }

    async fn list_dir(
        &self,
        _path: &str,
        _plugin_id: &str,
    ) -> Result<Vec<crate::core::tools::primitive::DirEntry>, AppError> {
        unreachable!("the built-in skill load test only reads a file")
    }

    async fn write_file(
        &self,
        _path: &str,
        _content: &str,
        _overwrite: bool,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::WriteFileResult, AppError> {
        unreachable!("the built-in skill load test only reads a file")
    }

    async fn edit_file(
        &self,
        _path: &str,
        _edits: Vec<crate::core::tools::primitive::EditOperation>,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::EditFileResult, AppError> {
        unreachable!("the built-in skill load test only reads a file")
    }

    async fn execute_bash(
        &self,
        _command: &str,
        _cwd: Option<&str>,
        _plugin_id: &str,
        _foreground_wait_ms: Option<u64>,
    ) -> Result<crate::core::tools::primitive::BashResult, AppError> {
        unreachable!("the built-in skill load test only reads a file")
    }

    async fn require_user_confirmation(
        &self,
        _operation: crate::core::tools::primitive::PrimitiveOperation,
        _preview: &str,
        _plugin_id: &str,
    ) -> Result<bool, AppError> {
        unreachable!("the built-in skill load test only reads a file")
    }
}

#[test]
fn verify_skill_materialized_content_declares_review_and_acceptance_flow() {
    let skill = embedded_text("verify/SKILL.md");
    assert!(skill.contains("name: verify"));
    assert!(skill.contains("run_in_background=true"));
    assert!(skill.contains("## Review against the plan"));
    assert!(skill.contains("## Acceptance flow"));
    assert!(!skill.contains("acceptance_commands"));
    assert!(!skill.contains("green_build_pass"));
    assert!(skill.contains("## UI acceptance"));
    assert!(
        embedded("verify/references/ui-checklist.md").is_some(),
        "the UI checklist must be available for progressive disclosure"
    );
    let connectors = embedded_text("connectors/SKILL.md");
    assert!(connectors.contains("name: connectors"));
    assert!(connectors.contains("tool_search"));
    assert!(connectors.contains("tool_describe"));
    assert!(connectors.contains("tool_call"));
    let skill_creator = embedded_text("skill-creator/SKILL.md");
    assert!(skill_creator.contains("name: skill-creator"));
    assert!(embedded("skill-creator/scripts/init_skill.py").is_some());
    assert!(embedded("skill-creator/scripts/quick_validate.py").is_some());
    let plugin_creator = embedded_text("plugin-creator/SKILL.md");
    assert!(plugin_creator.contains("name: plugin-creator"));
    assert!(plugin_creator.contains("package_install"));
    assert!(embedded("plugin-creator/scripts/init_plugin.mjs").is_some());
}

#[test]
fn embedded_skill_files_skip_installed_dependencies_and_dotfiles() {
    for (relative, _) in BUILTIN_SKILL_FILES {
        assert!(
            relative
                .split('/')
                .all(|segment| segment != "node_modules" && !segment.starts_with('.')),
            "{relative} must not be embedded"
        );
    }
    for required in [
        "verify/SKILL.md",
        "verify/scripts/bootstrap.mjs",
        "verify/scripts/package-lock.json",
    ] {
        assert!(embedded(required).is_some(), "{required} must be embedded");
    }
}

#[test]
fn skill_core_does_not_depend_on_connector_runtime() {
    // The static connectors skill is an asset like verify. Its loader must remain generic:
    // live catalog data belongs to tool_search results, not `core::skill`.
    for source in [
        include_str!("../mod.rs"),
        include_str!("../model.rs"),
        include_str!("../catalog.rs"),
        include_str!("../discovery.rs"),
        include_str!("../frontmatter.rs"),
        include_str!("../load.rs"),
    ] {
        assert!(
            !source.contains("McpManager") && !source.contains("ConnectorRegistry"),
            "core::skill must not import the connector runtime"
        );
    }
}

#[tokio::test]
async fn materialized_verify_skill_is_discovered_and_loadable() {
    let temp = tempfile::tempdir().expect("test temp directory");
    let workspace = temp.path().join("workspace");
    let work_dir = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("test workspace");

    let mut cfg = AppConfig::default();
    cfg.storage.work_dir = Some(work_dir.to_string_lossy().into_owned());

    let materialized_path =
        materialize_builtin_skills(&cfg).expect("materialize built-in verify skill");
    let skills = discover(&cfg, &workspace);
    let verify = skills
        .by_name
        .get("verify")
        .expect("discovery should find materialized verify skill");
    assert_eq!(verify.source, SkillSource::Managed);
    assert_eq!(
        std::fs::read_to_string(&verify.file_path).expect("read discovered skill"),
        std::fs::read_to_string(&materialized_path).expect("read materialized skill"),
        "discovery must reference the content materialized into the managed skill root"
    );

    let payload = load_skill_payload(&SkillFilePrimitive, "__test__", verify, None)
        .await
        .expect("load materialized verify skill through the normal loader");
    assert!(payload.contains("<skill name=\"verify\" location=\"SKILL.md\">"));
    assert!(payload.contains("## Verify by impact radius"));
    assert!(payload.contains("## Review against the plan"));
    assert!(payload.contains("## Acceptance flow"));
    assert!(payload.contains("reuse still-valid results"));
    assert!(payload.contains("Reuse:"));
    assert!(payload.contains("a full project run is not the default"));
    assert!(!payload.contains("you may only widen, never narrow"));
    assert!(!payload.contains("loop back to"));
    assert!(!payload.contains("Review edits found while verifying"));
    assert!(!payload.contains("complete check set"));
    assert!(!payload.contains("Scale the checks"));
    assert!(payload.contains("## UI acceptance"));
    assert!(!payload.contains("name: verify"));

    let checklist = load_skill_payload(
        &SkillFilePrimitive,
        "__test__",
        verify,
        Some("references/ui-checklist.md"),
    )
    .await
    .expect("load UI checklist through the normal loader");
    assert!(checklist.contains("UI acceptance checklist"));
    assert!(checklist.contains("Capture structural, visual, and runtime evidence"));

    let connectors = skills
        .by_name
        .get("connectors")
        .expect("discovery should find materialized connectors skill");
    assert_eq!(connectors.source, SkillSource::Managed);
    let connector_payload = load_skill_payload(&SkillFilePrimitive, "__test__", connectors, None)
        .await
        .expect("load materialized connectors skill through the normal loader");
    assert!(connector_payload.contains("## Deferred connector workflow"));
    assert!(connector_payload.contains("tool_search(source=\"<source>\")"));
}

#[tokio::test]
async fn creator_assets_are_complete_loadable_and_reusable_across_projects() {
    let temp = tempfile::tempdir().expect("test temp directory");
    let work_dir = temp.path().join("work");
    let workspace_a = temp.path().join("workspace-a");
    let workspace_b = temp.path().join("workspace-b");
    std::fs::create_dir_all(&workspace_a).unwrap();
    std::fs::create_dir_all(&workspace_b).unwrap();
    let mut cfg = AppConfig::default();
    cfg.storage.work_dir = Some(work_dir.to_string_lossy().into_owned());
    materialize_builtin_skills(&cfg).expect("materialize creators");

    for workspace in [&workspace_a, &workspace_b] {
        let skills = discover(&cfg, workspace);
        for (name, attachment, expected) in [
            (
                "skill-creator",
                "scripts/init_skill.py",
                "Create a portable Tomcat skill",
            ),
            (
                "plugin-creator",
                "scripts/init_plugin.mjs",
                "tomcat.registerTool",
            ),
        ] {
            let skill = skills.by_name.get(name).expect("creator discovered");
            assert_eq!(skill.source, SkillSource::Managed);
            let body = load_skill_payload(&SkillFilePrimitive, "__test__", skill, None)
                .await
                .expect("load creator body");
            assert!(
                body.contains(&format!("<skill name=\"{name}\"")),
                "the normal loader must return the creator entrypoint"
            );
            let attachment =
                load_skill_payload(&SkillFilePrimitive, "__test__", skill, Some(attachment))
                    .await
                    .expect("load creator attachment");
            assert!(attachment.contains(expected));
        }
    }
}

#[tokio::test]
async fn materialized_write_plans_skill_is_discovered_and_fully_loadable() {
    let temp = tempfile::tempdir().expect("test temp directory");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut cfg = AppConfig::default();
    cfg.storage.work_dir = Some(temp.path().join("work").to_string_lossy().into_owned());
    materialize_builtin_skills(&cfg).expect("materialize write-plans");

    let skills = discover(&cfg, &workspace);
    let skill = skills
        .resolve(crate::core::skill::catalog::WRITE_PLANS_SKILL_NAME)
        .expect("discover the built-in planning skill");
    assert_eq!(skill.source, SkillSource::Managed);
    let body = load_skill_payload(&SkillFilePrimitive, "__test__", skill, None)
        .await
        .expect("load planning skill body");
    assert!(body.contains("<skill name=\"write-plans\" location=\"SKILL.md\">"));
    assert!(body.contains("references/tomcat-plan-workflow.md"));
    assert!(body.contains("references/plan-structure.md"));
    assert!(body.contains("references/writing-standards.md"));
    assert!(body.contains("references/final-check.md"));
    assert!(!body.contains("## Avoid over-design"));
    assert!(!body.contains("name: write-plans"));
    assert!(body.contains("references/parallel-plan.md"));
    let workers = skills
        .resolve("dispatch-workers")
        .expect("explicitly loadable");
    assert!(
        !crate::core::skill::catalog::render_available_skills_block(&skills, 20000, 200)
            .block
            .contains("dispatch-workers")
    );
    for file in [
        None,
        Some("references/plan.md"),
        Some("references/user-request.md"),
    ] {
        load_skill_payload(&SkillFilePrimitive, "__test__", workers, file)
            .await
            .expect("load Worker instructions");
    }

    for (file, expected) in [
        ("references/tomcat-plan-workflow.md", "# Tomcat Plan Workflow"),
        ("references/writing-standards.md", "# Plan Writing Standards"),
        ("references/final-check.md", "# Final Check"),
        ("references/parallel-plan.md", "# Parallel plan"),
        (
            "references/plan-structure.md",
            "`MUST`: Format each problem or requirement section heading as `Issue N: Description` or `Requirement N: Description`.",
        ),
    ] {
        let payload = load_skill_payload(&SkillFilePrimitive, "__test__", skill, Some(file))
            .await
            .expect("load planning skill attachment");
        assert!(payload.contains(expected), "missing content in {file}");
    }
}

#[test]
fn materialization_is_idempotent_and_refreshes_changed_managed_assets() {
    let temp = tempfile::tempdir().expect("test temp directory");
    let mut cfg = AppConfig::default();
    cfg.storage.work_dir = Some(temp.path().join("work").to_string_lossy().into_owned());

    let skill_path = materialize_builtin_skills(&cfg).expect("initial materialization");
    let checklist_path = skill_path
        .parent()
        .expect("SKILL.md parent")
        .join("references")
        .join("ui-checklist.md");
    let original_skill = std::fs::read(&skill_path).expect("read materialized skill");
    let original_checklist = std::fs::read(&checklist_path).expect("read materialized checklist");

    materialize_builtin_skills(&cfg).expect("idempotent materialization");
    assert_eq!(
        std::fs::read(&skill_path).expect("read idempotent skill"),
        original_skill
    );

    let old_skill = String::from_utf8(original_skill.clone()).unwrap().replace(
        "- If acceptance produced screenshots, embed every final PNG behind the verdict, failures included, one `![feature · viewport](/absolute/path.png)` each, and match the count before replying. Skip only debug or superseded shots; never substitute a representative image, collage, or folder link.",
        "- If acceptance produced screenshots, embed the representative PNGs in the final reply with `![what it shows](/absolute/path.png)` instead of only listing their paths.",
    );
    assert!(old_skill.contains("the representative PNGs"));
    std::fs::write(&skill_path, old_skill).unwrap();
    materialize_builtin_skills(&cfg).expect("upgrade the previous screenshot delivery rule");
    assert_eq!(std::fs::read(&skill_path).unwrap(), original_skill);

    std::fs::write(&checklist_path, "stale managed content").expect("mutate managed file");
    materialize_builtin_skills(&cfg).expect("refresh changed managed asset");
    assert_eq!(
        std::fs::read(&checklist_path).expect("read refreshed checklist"),
        original_checklist
    );
}

#[test]
fn materialized_verify_skill_writes_all_script_files_without_touching_dependencies() {
    let temp = tempfile::tempdir().expect("test temp directory");
    let mut cfg = AppConfig::default();
    cfg.storage.work_dir = Some(temp.path().join("work").to_string_lossy().into_owned());

    let skill_path = materialize_builtin_skills(&cfg).expect("materialize verify skill");
    let skill_root = skill_path.parent().expect("skill root");
    for relative_path in [
        "SKILL.md",
        "references/ui-checklist.md",
        "scripts/bootstrap.mjs",
        "scripts/browser-path.mjs",
        "scripts/shot.mjs",
        "scripts/package.json",
        "scripts/package-lock.json",
    ] {
        let materialized = skill_root.join(relative_path);
        assert_eq!(
            std::fs::read(&materialized).expect("read materialized asset"),
            embedded(&format!("verify/{relative_path}")).expect("embedded verify asset"),
            "asset {relative_path} must be written byte-for-byte"
        );
    }

    let node_modules_sentinel = skill_root.join("scripts/node_modules/sentinel");
    let browser_cache_sentinel = temp.path().join("work/cache/playwright/sentinel");
    assert!(!node_modules_sentinel.exists());
    assert!(!browser_cache_sentinel.exists());
    std::fs::create_dir_all(node_modules_sentinel.parent().unwrap()).unwrap();
    std::fs::create_dir_all(browser_cache_sentinel.parent().unwrap()).unwrap();
    std::fs::write(&node_modules_sentinel, "preserve dependency").unwrap();
    std::fs::write(&browser_cache_sentinel, "preserve browser").unwrap();

    materialize_builtin_skills(&cfg).expect("re-materialize verify skill");
    assert_eq!(
        std::fs::read_to_string(node_modules_sentinel).unwrap(),
        "preserve dependency"
    );
    assert_eq!(
        std::fs::read_to_string(browser_cache_sentinel).unwrap(),
        "preserve browser"
    );
}

#[test]
fn project_and_agent_verify_skills_shadow_the_managed_copy() {
    let temp = tempfile::tempdir().expect("test temp directory");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let mut cfg = AppConfig::default();
    cfg.storage.work_dir = Some(temp.path().join("work").to_string_lossy().into_owned());
    materialize_builtin_skills(&cfg).expect("materialize managed verify");
    let roots = skill_roots(&cfg, &workspace).expect("skill roots");
    let project_root = &roots[0].1;
    let agent_root = &roots[1].1;
    let shadow = "---\nname: verify\ndescription: shadow\n---\nshadow\n";

    std::fs::create_dir_all(project_root.join("verify")).expect("project shadow directory");
    std::fs::write(project_root.join("verify/SKILL.md"), shadow).expect("project shadow");
    std::fs::create_dir_all(agent_root.join("verify")).expect("agent shadow directory");
    std::fs::write(agent_root.join("verify/SKILL.md"), shadow).expect("agent shadow");

    let skills = discover(&cfg, &workspace);
    let verify = skills.by_name.get("verify").expect("verify discovered");
    assert_eq!(verify.source, SkillSource::Project);
    assert_eq!(
        std::fs::read_to_string(&verify.file_path).expect("project content"),
        shadow
    );
}
