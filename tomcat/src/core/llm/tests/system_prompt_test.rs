use super::super::system_prompt::*;
use crate::core::skill::{Skill, SkillSet, SkillSource};
use crate::infra::config::SkillsConfig;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn build_system_prompt_with_state(context: WorkspaceContext, state: WorkspaceState) -> String {
    build_system_prompt_with_state_and_skills(context, state, None, None, 0)
}

fn build_system_prompt_with_state_and_skills(
    context: WorkspaceContext,
    state: WorkspaceState,
    skill_set: Option<&SkillSet>,
    skill_cfg: Option<&SkillsConfig>,
    context_budget_chars: usize,
) -> String {
    let mut builder = SystemPromptBuilder::default();
    builder.register(Box::new(WorkspaceStateSection::new(state)));
    if let (Some(skill_set), Some(skill_cfg)) = (skill_set, skill_cfg) {
        if let Some(section) =
            AvailableSkillsSection::from_skill_set(skill_set, context_budget_chars, skill_cfg)
        {
            builder.register(Box::new(section));
        }
    }
    builder.build(&context)
}

#[test]
fn build_system_prompt_contains_tools_and_workspace() {
    let prompt = build_system_prompt("/home/user/workspace");
    assert!(prompt.contains("read"));
    assert!(!prompt.contains("read_file"));
    assert!(prompt.contains("write"));
    assert!(!prompt.contains("write_file"));
    assert!(prompt.contains("edit"));
    assert!(!prompt.contains("edit_file"));
    // T2-P0-016 PR-E 命名闸：bash 工具短名（catalog `name: "bash"`，对外可见名）
    // 在 prompt 中出现；旧名 `execute_bash` 已撤出 prompt（与 read/write/edit 同口径）。
    assert!(prompt.contains("bash"));
    assert!(!prompt.contains("execute_bash"));
    assert!(prompt.contains("list_dir"));
    assert!(prompt.contains("search_files"));
    assert!(prompt.contains("config_get"));
    assert!(prompt.contains("config_set"));
    assert!(prompt.contains("/home/user/workspace"));
    assert!(prompt.contains("coding assistant"));
}

#[test]
fn planning_surface_omits_package_install_but_chat_surface_keeps_it() {
    let planning =
        ToolSurface::from_plugin_tools_with_runtime_policies(false, false, false, true, &[]);
    let chat = ToolSurface::from_plugin_tools_with_runtime_policies(false, false, true, true, &[]);
    let has = |surface: &ToolSurface, name: &str| {
        surface
            .function_definitions()
            .iter()
            .any(|definition| definition["function"]["name"].as_str() == Some(name))
    };

    assert!(!has(&planning, "resume_agent"));
    assert!(has(&chat, "resume_agent"));
    assert!(!has(&planning, "package_install"));
    assert!(has(&chat, "package_install"));
    for (surface, expected) in [
        (&planning, vec!["explorer"]),
        (&chat, vec!["explorer", "worker"]),
    ] {
        let def = surface
            .function_definitions()
            .iter()
            .find(|d| d["function"]["name"] == "dispatch_agent")
            .unwrap();
        let props = &def["function"]["parameters"]["properties"]["tasks"]["items"]["properties"];
        assert_eq!(props["type"]["enum"], serde_json::json!(expected));
        if expected.contains(&"worker") {
            assert!(def["function"]["description"]
                .as_str()
                .unwrap()
                .contains("explicit Worker requests only"));
        }
        assert!(props.get("id").is_none());
        assert_eq!(props.get("repo").is_some(), expected.len() == 2);
        assert!(props.get("name").is_none());
        assert_eq!(
            def["function"]["description"]
                .as_str()
                .unwrap()
                .contains("dispatch-workers"),
            expected.len() == 2
        );
    }
}

#[test]
fn build_system_prompt_omits_dynamic_time() {
    let prompt = build_system_prompt("/tmp");
    assert!(!prompt.contains("Current date and time:"));
    assert!(!prompt.contains("{now}"));
    assert!(prompt.contains("Agent workspace directory"));
}

#[test]
fn build_system_prompt_is_deterministic_for_identical_inputs() {
    assert_eq!(
        build_system_prompt("/tmp"),
        build_system_prompt("/tmp"),
        "static inputs must produce byte-identical system prompts"
    );
    assert_eq!(
        build_system_prompt_with_state(fixture_context(), fixture_state()),
        build_system_prompt_with_state(fixture_context(), fixture_state()),
        "identical workspace state must produce byte-identical system prompts"
    );
}

#[test]
fn build_system_prompt_contains_anti_hallucination_constraint() {
    let prompt = build_system_prompt("/tmp");
    assert!(
        prompt.contains("Only claim you can access"),
        "system prompt 应包含防幻觉约束"
    );
}

#[test]
fn build_system_prompt_prefers_search_files_over_bash_search() {
    let prompt = build_system_prompt("/tmp");
    assert!(
        prompt.contains("prefer it over bash with grep/find/ls -R"),
        "system prompt 应引导模型优先使用 search_files，而不是 bash 搜索"
    );
}

#[test]
fn build_system_prompt_contains_paged_reading_guide() {
    let prompt = build_system_prompt("/tmp");
    assert!(
        prompt.contains("Tool result persisted"),
        "system prompt should contain paged reading guide"
    );
}

#[test]
fn build_system_prompt_contains_edit_workflow_guidance() {
    let prompt = build_system_prompt("/tmp");
    assert!(
        prompt.contains("Default file-edit workflow: read -> edit"),
        "system prompt 应包含 read -> edit 工作流"
    );
    assert!(
        prompt.contains("read(hashline=true) -> hashline_edit"),
        "system prompt 应包含 hashline_edit 工作流"
    );
    assert!(
        prompt.contains("prefer edit for prose and Markdown"),
        "system prompt 应引导 prose / Markdown 使用普通 edit"
    );
    assert!(
        prompt.contains("never mix anchors from separate reads"),
        "system prompt 应禁止混用多次 read 的 hashline 锚点"
    );
    assert!(
        prompt.contains("line-count changes do not shift other batch anchors"),
        "system prompt 应说明 hashline 批量编辑采用原快照语义"
    );
    assert!(
        prompt.contains("never include display prefixes"),
        "system prompt 应提醒不要把 read 展示前缀粘进 old_content"
    );
    assert!(
        prompt.contains("small, unique, exact, and one continuous excerpt"),
        "system prompt 应要求 old_content 是小且唯一的连续原文"
    );
    assert!(
        prompt.contains("use that current text for the next edit"),
        "system prompt 应引导模型使用 edit 成功回传的当前视图"
    );
}

#[test]
fn build_system_prompt_contains_parallel_and_verification_sections() {
    let prompt = build_system_prompt("/tmp");
    assert!(
        prompt.contains("Parallel tool calls"),
        "system prompt 应包含并行工具段"
    );
    assert!(
        prompt.contains("Finishing and verifying"),
        "system prompt 应包含收尾/验证段"
    );
    assert!(prompt.contains("For ordinary CHAT changes"));
    assert!(prompt.contains("In PLAN or EXEC"));
    assert!(prompt.contains("task_output"));
    assert!(!prompt.contains("Mini verification"));
}

#[test]
fn build_system_prompt_contains_output_conventions_section() {
    let prompt = build_system_prompt("/tmp");
    assert!(prompt.contains("Output conventions"));
    assert!(prompt.contains("clickable file link"));
    assert!(prompt.contains("![mockup](docs/mockup.png)"));
    assert!(prompt.contains("use `![alt](path)` only"));
    assert!(prompt.contains("Do not emit `file://`, `vscode://`"));
    assert!(prompt.contains(
        "Only local workspace or temporary-directory filesystem paths can render inline"
    ));
    assert!(prompt.contains("workspace-relative path"));
    assert!(prompt.contains("Do not emit bare filenames"));
}

#[test]
fn build_system_prompt_injects_aggregated_tool_guidelines() {
    let prompt = build_system_prompt("/tmp");
    // 占位符必须被替换（不能把 `{tool_guidelines}` 原样发给模型）。
    assert!(!prompt.contains("{tool_guidelines}"));
    assert!(prompt.contains("clickable `path:line`"));
    assert!(prompt.contains("never print a code block pretending to edit"));
    // UI 内核（#8）不再来自工具 guidelines，而是 core_identity 的运营原则。
    assert!(prompt.contains("Put user experience first"));
}

#[test]
fn new_sections_sit_in_priority_order() {
    let prompt = build_system_prompt("/tmp");
    let tool_pos = prompt.find("Guidelines:").expect("tool instructions");
    let output_pos = prompt
        .find("Output conventions")
        .expect("output conventions");
    let parallel_pos = prompt.find("Parallel tool calls").expect("parallel");
    let paged_pos = prompt.find("Tool result persisted").expect("paged");
    let bg_pos = prompt.find("Background bash tasks").expect("background");
    let verify_pos = prompt
        .find("Finishing and verifying")
        .expect("verification");
    let ctx_pos = prompt
        .find("Agent workspace directory (agent_workspace_dir):")
        .expect("workspace ctx");
    // tool(20) < output(21) < parallel(22) < paged(25) < background(30) < verification(50) < workspace_ctx(200)
    assert!(
        tool_pos < output_pos,
        "output conventions 应在 tool_instructions 之后"
    );
    assert!(
        output_pos < parallel_pos,
        "output conventions 应在 parallel 之前"
    );
    assert!(parallel_pos < paged_pos, "parallel 应在 paged 之前");
    assert!(paged_pos < bg_pos, "paged 应在 background 之前");
    assert!(bg_pos < verify_pos, "verification 应在 background 之后");
    assert!(verify_pos < ctx_pos, "verification 应在 workspace ctx 之前");
}

#[test]
fn builder_sections_ordered_by_priority() {
    struct HighPriority;
    impl SystemPromptSection for HighPriority {
        fn section_name(&self) -> &str {
            "high"
        }
        fn render(&self, _: &WorkspaceContext) -> String {
            "HIGH".to_string()
        }
        fn priority(&self) -> u32 {
            1
        }
    }
    struct LowPriority;
    impl SystemPromptSection for LowPriority {
        fn section_name(&self) -> &str {
            "low"
        }
        fn render(&self, _: &WorkspaceContext) -> String {
            "LOW".to_string()
        }
        fn priority(&self) -> u32 {
            999
        }
    }

    let mut builder = SystemPromptBuilder::new();
    builder.register(Box::new(LowPriority));
    builder.register(Box::new(HighPriority));
    let output = builder.build(&fixture_context());
    let high_pos = output.find("HIGH").unwrap();
    let low_pos = output.find("LOW").unwrap();
    assert!(high_pos < low_pos, "HIGH should come before LOW");
}

#[test]
fn custom_section_appears_in_output() {
    struct CustomSection;
    impl SystemPromptSection for CustomSection {
        fn section_name(&self) -> &str {
            "custom"
        }
        fn render(&self, _: &WorkspaceContext) -> String {
            "CUSTOM_CONTENT".to_string()
        }
    }

    let mut builder = SystemPromptBuilder::default();
    builder.register(Box::new(CustomSection));
    let output = builder.build(&fixture_context());
    assert!(output.contains("CUSTOM_CONTENT"));
}

#[test]
fn system_prompt_reflects_runtime_permission_skill_and_plugin_tool_changes() {
    let baseline = build_system_prompt_with_state(fixture_context(), fixture_state());

    let mut permission_state = fixture_state();
    permission_state.read_write.push(WorkspaceRootDescriptor {
        path: "/Users/yan/newly-authorized".into(),
        label: "session_grant".into(),
        alias: None,
        description: Some("granted during the session".into()),
    });
    let permission_changed = build_system_prompt_with_state(fixture_context(), permission_state);
    assert_ne!(baseline, permission_changed);
    assert!(permission_changed.contains("/Users/yan/newly-authorized"));

    let skills = fixture_skill_set();
    let skills_baseline = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&skills),
        Some(&SkillsConfig::default()),
        400_000,
    );
    let mut changed_skills = fixture_skill_set();
    changed_skills.by_name.insert(
        "deploy".into(),
        Skill {
            name: "deploy".into(),
            description: "Deploy the current release".into(),
            file_path: PathBuf::from("/tmp/deploy/SKILL.md"),
            base_dir: PathBuf::from("/tmp/deploy"),
            source: SkillSource::Project,
            allowed_tools: Some(vec!["bash".into()]),
            disable_model_invocation: false,
        },
    );
    let skills_changed = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&changed_skills),
        Some(&SkillsConfig::default()),
        400_000,
    );
    assert_ne!(skills_baseline, skills_changed);
    assert!(skills_changed.contains("Deploy the current release"));

    let mut plugin_context = fixture_context();
    plugin_context.tool_lines = Some(format!(
        "{}\n- plugin_echo: Echo text through the plugin runtime.",
        crate::core::tools::contract::catalog::render_core_identity_tool_lines_with_policy(false)
    ));
    let plugin_changed = build_system_prompt_with_state(plugin_context, fixture_state());
    assert_ne!(baseline, plugin_changed);
    assert!(plugin_changed.contains("plugin_echo"));
}

#[test]
fn stable_system_prompt_excludes_runtime_workspace_state() {
    let skills = fixture_skill_set();
    let first = build_system_prompt_with_skills(
        fixture_context(),
        Some(&skills),
        Some(&SkillsConfig::default()),
        400_000,
    );
    let second = build_system_prompt_with_skills(
        fixture_context(),
        Some(&skills),
        Some(&SkillsConfig::default()),
        400_000,
    );
    assert_eq!(first, second);
    assert!(!first.contains("Workspace State"));

    let mut granted = fixture_state();
    granted.read_write.push(WorkspaceRootDescriptor {
        path: "/Users/yan/newly-authorized".into(),
        label: "session_grant".into(),
        alias: None,
        description: Some("granted during the session".into()),
    });
    let runtime_tail = WorkspaceStateSection::new(granted).render(&fixture_context());
    assert!(runtime_tail.contains("/Users/yan/newly-authorized"));
    assert!(!first.contains("/Users/yan/newly-authorized"));
}

#[test]
fn user_instructions_invalidate_snapshot_without_leaking_into_default_builders() {
    let context = fixture_context();
    let surface = ToolSurface::from_plugin_tools(false, &[]);
    let rules = "## User Custom Instructions\n\n### Source: .cursor/rules/team.mdc\nDescription: team\nRULE_OLD";
    let mut snapshot = SystemPromptSnapshot::new(&context, &surface, None, None, 400_000, rules);
    assert!(snapshot.system_text().contains(rules));
    assert!(!snapshot.refresh(&context, &surface, None, None, 400_000, rules));
    assert!(snapshot.refresh(
        &context,
        &surface,
        None,
        None,
        400_000,
        &rules.replace("OLD", "NEW")
    ));
    assert!(!snapshot.system_text().contains("RULE_OLD"));
    assert!(snapshot.refresh(&context, &surface, None, None, 400_000, ""));
    assert!(!snapshot.system_text().contains("User Custom Instructions"));
    assert!(
        !SystemPromptSnapshot::new(&context, &surface, None, None, 400_000, "")
            .system_text()
            .contains("RULE_OLD")
    );
}

fn plugin_tool(name: &str, description: &str) -> crate::core::tools::contract::registry::Tool {
    crate::core::tools::contract::registry::Tool {
        name: name.to_string(),
        label: name.to_string(),
        description: description.to_string(),
        parameters: serde_json::json!({"type": "object"}),
        plugin_id: "test-plugin".to_string(),
        is_enabled: true,
        created_at: 0,
    }
}

#[test]
fn system_prompt_snapshot_reuses_unchanged_surface_and_rebuilds_with_plugin_change() {
    let skills = fixture_skill_set();
    let context = fixture_context();
    let first_surface =
        ToolSurface::from_plugin_tools(false, &[plugin_tool("plugin_alpha", "alpha tool")]);
    let mut snapshot = SystemPromptSnapshot::new(
        &context,
        &first_surface,
        Some(&skills),
        Some(&SkillsConfig::default()),
        400_000,
        "",
    );
    let stable_text = snapshot.system_text().to_string();
    let stable_tools = snapshot.tool_definitions().to_vec();
    let stable_signature = snapshot.signature().to_string();

    assert!(
        !snapshot.refresh(
            &context,
            &first_surface,
            Some(&skills),
            Some(&SkillsConfig::default()),
            400_000,
            "",
        ),
        "unchanged prompt inputs must preserve a byte-identical snapshot"
    );
    assert_eq!(snapshot.system_text(), stable_text);
    assert_eq!(snapshot.tool_definitions(), stable_tools);
    assert_eq!(snapshot.signature(), stable_signature);

    let changed_surface = ToolSurface::from_plugin_tools(
        false,
        &[
            plugin_tool("plugin_alpha", "alpha tool"),
            plugin_tool("plugin_beta", "beta tool"),
        ],
    );
    assert!(
        snapshot.refresh(
            &context,
            &changed_surface,
            Some(&skills),
            Some(&SkillsConfig::default()),
            400_000,
            "",
        ),
        "a plugin catalog change must rebuild both representations together"
    );
    assert!(snapshot.system_text().contains("- plugin_beta: beta tool"));
    assert_ne!(snapshot.signature(), stable_signature);
    let tool_names = snapshot
        .tool_definitions()
        .iter()
        .filter_map(|definition| definition["function"]["name"].as_str())
        .collect::<Vec<_>>();
    assert!(tool_names.contains(&"plugin_beta"));
}

#[test]
fn tool_surface_is_byte_stable_when_registry_observation_order_changes() {
    let alpha = plugin_tool("plugin_alpha", "alpha tool");
    let beta = plugin_tool("plugin_beta", "beta tool");
    let alphabetic = ToolSurface::from_plugin_tools(false, &[alpha.clone(), beta.clone()]);
    let reverse_observation = ToolSurface::from_plugin_tools(false, &[beta, alpha]);

    assert_eq!(
        alphabetic.signature(),
        reverse_observation.signature(),
        "the registry may not perturb cache affinity by changing observation order"
    );
    assert_eq!(
        alphabetic.function_definitions(),
        reverse_observation.function_definitions()
    );
    assert_eq!(
        alphabetic.identity_tool_lines(),
        reverse_observation.identity_tool_lines()
    );
}

#[test]
fn tool_surface_normalizes_nested_object_keys_without_invalidating_the_prompt() {
    let mut first = plugin_tool("plugin_schema", "same schema");
    first.parameters = serde_json::from_str(
        r#"{
        "type":"object",
        "properties":{"z":{"type":"array","items":{"anyOf":[
            {"type":"string","description":"first"},{"type":"integer","minimum":0}
        ]}},"a":{"type":"string","enum":["z","a"]}},
        "required":["z","a"]
    }"#,
    )
    .unwrap();
    let mut reordered = first.clone();
    reordered.parameters = serde_json::from_str(
        r#"{
        "required":["z","a"],
        "properties":{"a":{"enum":["z","a"],"type":"string"},"z":{
            "items":{"anyOf":[{"description":"first","type":"string"},
                {"minimum":0,"type":"integer"}]},"type":"array"}},
        "type":"object"
    }"#,
    )
    .unwrap();
    assert_eq!(first.parameters, reordered.parameters);
    let first = ToolSurface::from_plugin_tools(false, &[first]);
    let reordered = ToolSurface::from_plugin_tools(false, &[reordered]);
    assert_eq!(first.signature(), reordered.signature());
    // Normalize the actual provider-facing definitions too, not just their fingerprint.
    assert_eq!(
        serde_json::to_vec(first.function_definitions()).unwrap(),
        serde_json::to_vec(reordered.function_definitions()).unwrap()
    );
    let context = fixture_context();
    let mut snapshot = SystemPromptSnapshot::new(&context, &first, None, None, 400_000, "");
    assert!(!snapshot.refresh(&context, &reordered, None, None, 400_000, ""));
    let schema = &reordered
        .function_definitions()
        .iter()
        .find(|tool| tool["function"]["name"] == "plugin_schema")
        .unwrap()["function"]["parameters"];
    assert_eq!(schema["required"], serde_json::json!(["z", "a"]));
    assert_eq!(
        schema["properties"]["z"]["items"]["anyOf"][0]["type"],
        "string"
    );
}

#[test]
fn deferred_connector_surface_is_static_and_does_not_contain_mcp_schemas() {
    let before_any_mcp_connects = ToolSurface::from_plugin_tools_with_policies(false, true, &[]);
    let after_many_mcp_catalog_changes =
        ToolSurface::from_plugin_tools_with_policies(false, true, &[]);
    let disabled = ToolSurface::from_plugin_tools_with_policies(false, false, &[]);

    assert_eq!(
        before_any_mcp_connects.signature(),
        after_many_mcp_catalog_changes.signature(),
        "connection lifecycle never participates in the prompt-facing surface"
    );
    let deferred_names = before_any_mcp_connects
        .function_definitions()
        .iter()
        .filter_map(|definition| definition["function"]["name"].as_str())
        .filter(|name| name.starts_with("tool_"))
        .collect::<Vec<_>>();
    assert_eq!(
        deferred_names,
        vec!["tool_call", "tool_describe", "tool_run_code", "tool_search"]
    );
    assert!(
        !before_any_mcp_connects
            .identity_tool_lines()
            .contains("mcp__fake__capture"),
        "no concrete MCP name or schema may reach the cache prefix; the constant canonical-name syntax is allowed"
    );
    assert!(
        !disabled
            .function_definitions()
            .iter()
            .any(|definition| definition["function"]["name"].as_str() == Some("tool_search")),
        "the stable surface is gated by config, not connection state"
    );
}

#[test]
fn connectors_skill_index_is_static_in_the_prompt_cache_signature() {
    let context = fixture_context();
    let skills = fixture_skill_set();
    let surface = ToolSurface::from_plugin_tools_with_policies(true, true, &[]);
    let first = SystemPromptSnapshot::new(
        &context,
        &surface,
        Some(&skills),
        Some(&SkillsConfig::default()),
        400_000,
        "",
    );
    let after_connector_catalog_changes = SystemPromptSnapshot::new(
        &context,
        &surface,
        Some(&skills),
        Some(&SkillsConfig::default()),
        400_000,
        "",
    );

    assert_eq!(
        first.system_text(),
        after_connector_catalog_changes.system_text(),
        "the skill index remains static while tool_search carries live connector data"
    );
    assert_eq!(
        first.signature(),
        after_connector_catalog_changes.signature(),
        "the prompt-cache signature must include a byte-stable connectors entry"
    );
    assert!(
        first.system_text().contains(
            "<skill name=\"connectors\">Discover and invoke deferred connector tools through tool_search, tool_describe, and tool_call; use code only for fan-out or local result reduction.</skill>"
        ),
        "connectors must contribute fixed metadata only, never a live MCP catalog"
    );
    assert!(!first.system_text().contains("mcp__playwright__"));
}

fn fixture_state() -> WorkspaceState {
    WorkspaceState {
        read_write: vec![
            WorkspaceRootDescriptor {
                path: "/Users/yan/.tomcat/workspace-main".into(),
                label: "agent_definition_dir".into(),
                alias: None,
                description: None,
            },
            WorkspaceRootDescriptor {
                path: "/Users/yan/scratch".into(),
                label: "agent_workspace_root".into(),
                alias: Some("scratch".into()),
                description: Some("用户附加根".into()),
            },
        ],
        read_only: vec![WorkspaceRootDescriptor {
            path: "/Users/yan/.tomcat/agents/main/sessions".into(),
            label: "agent_trail_dir".into(),
            alias: None,
            description: None,
        }],
        path_rules: vec![
            PathRuleSummary {
                path: "/etc".into(),
                mode: "deny".into(),
                builtin: true,
            },
            PathRuleSummary {
                path: "/Users/yan/secrets".into(),
                mode: "deny".into(),
                builtin: false,
            },
            PathRuleSummary {
                path: "/Users/yan/refs".into(),
                mode: "readonly".into(),
                builtin: false,
            },
        ],
    }
}

fn fixture_context() -> WorkspaceContext {
    WorkspaceContext {
        agent_workspace_dir: "/Users/yan/proj".into(),
        agent_definition_dir: "/Users/yan/.tomcat/workspace-main".into(),
        agent_plans_dir: "~/.tomcat/plans".into(),
        agent_trail_dir: "/Users/yan/.tomcat/agents/main".into(),
        tool_lines: None,
    }
}

#[test]
fn workspace_state_section_renders_read_write() {
    let state = fixture_state();
    let description = state.read_write[1].description.clone().unwrap();
    let s = WorkspaceStateSection::new(state).render(&fixture_context());
    assert!(s.contains("Workspace State"));
    assert!(s.contains("/Users/yan/.tomcat/workspace-main"));
    assert!(s.contains("[agent_definition_dir]"));
    assert!(!s.contains("[agent_workspace_dir]"));
    assert!(s.contains("/Users/yan/scratch"));
    assert!(s.contains("alias=scratch"));
    assert!(s.contains(&format!("desc={description:?}")));
    assert!(!s.contains("[dragged_path]"));
}

#[test]
fn workspace_state_section_renders_read_only_and_agent_dir() {
    let s = WorkspaceStateSection::new(fixture_state()).render(&fixture_context());
    assert!(s.contains("READ (but NOT write)"));
    assert!(s.contains("/Users/yan/.tomcat/agents/main/sessions"));
    assert!(s.contains("[agent_trail_dir]"));
    assert!(!s.contains("Agent runtime trail"));
}

#[test]
fn workspace_state_section_renders_path_rules_with_builtin_tag() {
    let s = WorkspaceStateSection::new(fixture_state()).render(&fixture_context());
    assert!(s.contains("Path rules in effect:"));
    let deny_line = s
        .lines()
        .find(|l| l.contains("deny:"))
        .expect("should have deny line");
    assert!(deny_line.contains("/etc [builtin]"));
    assert!(deny_line.contains("/Users/yan/secrets"));
    // 用户自定义不带 [builtin]
    assert!(!deny_line.contains("/Users/yan/secrets [builtin]"));
    let ro_line = s
        .lines()
        .find(|l| l.contains("readonly:"))
        .expect("should have readonly line");
    assert!(ro_line.contains("/Users/yan/refs"));
}

#[test]
fn workspace_state_section_mentions_config_tools() {
    let s = WorkspaceStateSection::new(fixture_state()).render(&fixture_context());
    assert!(s.contains("config_get"));
    assert!(s.contains("config_set"));
    assert!(s.contains("DO NOT write to ~/.tomcat/tomcat.config.toml"));
}

#[test]
fn workspace_state_section_handles_empty_state() {
    let st = WorkspaceState {
        read_write: vec![],
        read_only: vec![],
        path_rules: vec![],
    };
    let s = WorkspaceStateSection::new(st).render(&fixture_context());
    assert!(s.contains("no read/write directories"));
    // 没有 read_only / path_rules 行
    assert!(!s.contains("READ (but NOT write)"));
    assert!(!s.contains("Path rules in effect:"));
    assert!(!s.contains("Agent trail dir"));
    // 但 config_get 工具引导仍要保留
    assert!(s.contains("config_get"));
}

#[test]
fn build_system_prompt_with_state_includes_workspace_state() {
    let prompt = build_system_prompt_with_state(fixture_context(), fixture_state());
    assert!(prompt.contains("Workspace State"));
    assert!(prompt.contains("/Users/yan/.tomcat/workspace-main"));
    assert!(prompt.contains("Agent workspace directory (agent_workspace_dir): /Users/yan/proj"));
    // 默认 4 个 section + 新加的 1 个，仍包含工具说明
    assert!(prompt.contains("read"));
    assert!(!prompt.contains("read_file"));
    assert!(prompt.contains("edit"));
    assert!(!prompt.contains("edit_file"));
    assert!(!prompt.contains("Current date and time"));
}

#[test]
fn workspace_state_priority_between_paged_reading_and_workspace_context() {
    let prompt = build_system_prompt_with_state(fixture_context(), fixture_state());
    // priority 顺序：core(10) < tool(20) < paged(30) < workspace_state(150) < workspace_ctx(200)
    let paged_pos = prompt.find("Tool result persisted").expect("paged section");
    let state_pos = prompt.find("Workspace State").expect("state section");
    let ctx_pos = prompt
        .find("Agent workspace directory (agent_workspace_dir):")
        .expect("workspace ctx");
    assert!(paged_pos < state_pos, "state 应在 paged 之后");
    assert!(state_pos < ctx_pos, "state 应在 workspace ctx 之前");
}

#[test]
fn explicit_invocations_only_belong_to_the_main_session() {
    let instruction = "If a user message contains a <command> or <skill> block";
    let main = build_system_prompt_with_state(fixture_context(), fixture_state());
    assert!(main.contains(instruction));
    let worker = build_worker_system_prompt(
        fixture_context(),
        &[serde_json::json!({"function":{"name":"load_skill"}})],
        &fixture_skill_set(),
        &SkillsConfig::default(),
        400_000,
        String::new(),
        &serde_json::json!({}),
    );
    assert!(worker.contains("load_skill"));
    assert!(!worker.contains(instruction));
}

#[test]
fn workspace_context_section_describes_three_directories() {
    let prompt = build_system_prompt_with_state(fixture_context(), fixture_state());
    assert!(prompt.contains("working directory of the current session"));
    assert!(!prompt.contains("when tomcat chat was launched"));
    assert!(prompt.contains("Agent workspace directory (agent_workspace_dir): /Users/yan/proj"));
    assert!(prompt.contains("current directory"));
    assert!(prompt.contains("NOT automatically authorized"));
    assert!(prompt.contains("Agent definition directory (agent_definition_dir):"));
    assert!(prompt.contains("Permission: read/write"));
    assert!(prompt.contains("Agent plans directory (agent_plans_dir): ~/.tomcat/plans"));
    assert!(prompt.contains("plan-aware guards decide whether write/edit is allowed"));
    assert!(prompt.contains("Agent trail directory (agent_trail_dir):"));
    assert!(prompt.contains("Permission: read-only"));
    assert!(prompt.contains("Do NOT treat it as the user's current directory"));
}

#[test]
fn build_system_prompt_with_state_and_skills_includes_available_skills_block() {
    let prompt = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&fixture_skill_set()),
        Some(&SkillsConfig::default()),
        400_000,
    );
    assert!(prompt.contains("<available_skills>"));
    assert!(prompt.contains("<skill name=\"commit\">"));
    assert!(prompt.contains("Create a git commit"));
    assert!(!prompt.contains("hidden-review"));
}

#[test]
fn available_skills_section_renders_metadata_only() {
    let prompt = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&fixture_skill_set()),
        Some(&SkillsConfig::default()),
        400_000,
    );
    assert!(prompt.contains("<skill name=\"commit\">Create a git commit</skill>"));
    assert!(!prompt.contains("/tmp/commit/SKILL.md"));
    assert!(!prompt.contains("# Commit"));
}

#[test]
fn skills_prompt_truncates_at_budget() {
    let overhead = crate::core::prompts::render(
        crate::core::prompts::PromptKey::SystemAvailableSkills,
        &[("skills_block", "")],
    )
    .len();
    let cfg = SkillsConfig {
        prompt_budget_pct: 0,
        prompt_budget_floor_chars: overhead + 30,
        ..SkillsConfig::default()
    };
    let prompt = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&fixture_skill_set()),
        Some(&cfg),
        overhead + 30,
    );
    assert!(prompt.contains("<available_skills>"));
    assert!(prompt.contains("<skill name=\"commit\" />"));
    assert!(!prompt.contains("Create a git commit"));
}

#[test]
fn disabled_skill_absent_from_prompt() {
    let prompt = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&fixture_skill_set()),
        Some(&SkillsConfig::default()),
        400_000,
    );
    assert!(prompt.contains("commit"));
    assert!(!prompt.contains("hidden-review"));
    assert!(!prompt.contains("Only for manual reviewer usage"));
}

#[test]
fn skills_disabled_omits_available_skills_section() {
    let prompt = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&fixture_skill_set()),
        Some(&SkillsConfig {
            enabled: false,
            ..SkillsConfig::default()
        }),
        400_000,
    );
    assert!(!prompt.contains("<available_skills>"));
    assert!(!prompt.contains("<skill name=\"commit\">"));
}

#[test]
fn available_skills_section_sits_before_workspace_state() {
    let prompt = build_system_prompt_with_state_and_skills(
        fixture_context(),
        fixture_state(),
        Some(&fixture_skill_set()),
        Some(&SkillsConfig::default()),
        400_000,
    );
    let skills_pos = prompt
        .find("<available_skills>")
        .expect("available skills section");
    let state_pos = prompt.find("Workspace State").expect("workspace state");
    assert!(
        skills_pos < state_pos,
        "skills section should come before workspace state"
    );
}

fn fixture_skill_set() -> SkillSet {
    let mut by_name = BTreeMap::new();
    by_name.insert(
        "commit".into(),
        Skill {
            name: "commit".into(),
            description: "Create a git commit".into(),
            file_path: PathBuf::from("/tmp/commit/SKILL.md"),
            base_dir: PathBuf::from("/tmp/commit"),
            source: SkillSource::Project,
            allowed_tools: Some(vec!["bash".into(), "read".into()]),
            disable_model_invocation: false,
        },
    );
    by_name.insert(
        "hidden-review".into(),
        Skill {
            name: "hidden-review".into(),
            description: "Only for manual reviewer usage".into(),
            file_path: PathBuf::from("/tmp/hidden-review/SKILL.md"),
            base_dir: PathBuf::from("/tmp/hidden-review"),
            source: SkillSource::Project,
            allowed_tools: None,
            disable_model_invocation: true,
        },
    );
    by_name.insert(
        "connectors".into(),
        Skill {
            name: "connectors".into(),
            description: "Discover and invoke deferred connector tools through tool_search, tool_describe, and tool_call; use code only for fan-out or local result reduction.".into(),
            file_path: PathBuf::from("/tmp/connectors/SKILL.md"),
            base_dir: PathBuf::from("/tmp/connectors"),
            source: SkillSource::Managed,
            allowed_tools: Some(vec![
                "tool_search".into(),
                "tool_describe".into(),
                "tool_call".into(),
                "tool_run_code".into(),
            ]),
            disable_model_invocation: false,
        },
    );
    SkillSet {
        by_name,
        diagnostics: Vec::new(),
        warnings: Vec::new(),
    }
}
