use crate::core::plan_runtime::{review::Finding, NextAction};
use crate::core::prompts::{load, render, PromptKey};

const WRITE_PLANS_SKILL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/skills/write-plans/SKILL.md"
));
const FINAL_CHECK: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/skills/write-plans/references/final-check.md"
));
const PLAN_WORKFLOW: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/skills/write-plans/references/tomcat-plan-workflow.md"
));
const WRITING_STANDARDS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/skills/write-plans/references/writing-standards.md"
));
const PLAN_STRUCTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/skills/write-plans/references/plan-structure.md"
));

#[test]
fn planner_prompt_is_a_short_write_plans_entrypoint() {
    let s = load(PromptKey::PlannerReminder);
    assert!(s
        .trim_start()
        .starts_with("<system_reminder kind=\"planner\">"));
    assert!(s.trim_end().ends_with("</system_reminder>"));
    assert!(s.contains("You are in PLAN mode."));
    assert!(s.contains("NOT to execute it."));
    assert!(s.contains(&format!(
        "call `load_skill` with `name=\"{}\"`",
        crate::core::skill::catalog::WRITE_PLANS_SKILL_NAME
    )));
    assert!(s.contains("Before planning or revising a plan"));
    assert!(s.contains("unless its instructions are already in this conversation"));
    for old_section in [
        "Behavior contract",
        "## Design and explanation standards",
        "## Avoid over-design",
        "## Plan structure",
        "## Verification hints in plans",
    ] {
        assert!(
            !s.contains(old_section),
            "planner must not inline {old_section}"
        );
    }
}

#[test]
fn write_plans_workflow_routes_tools_and_keeps_only_cross_tool_rules() {
    let s = PLAN_WORKFLOW;

    // 正向：路由表与跨工具时序仍交代清楚。
    for tool in [
        "create_plan",
        "edit",
        "hashline_edit",
        "update_plan",
        "ask_question",
        "dispatch_agent",
        "start_plan",
    ] {
        assert!(s.contains(tool), "write-plans 应仍指向 {tool}");
    }
    assert!(s.contains("only when the target text is not unique"));
    assert!(s.contains("edit the body first, then call `update_plan`"));
    assert!(s.contains("never create a second plan to express a revision"));
    assert!(s.contains("todos-board:auto"));
    assert!(s.contains("safety::enforce_write_path_policy"));
    assert!(s.contains("## Gates") && s.contains("## Decomposition"));

    // 反向：常驻层（planner 提醒 / 工具 schema / plan-structure）已被复述的内容一律不在本文件。
    for restated in [
        "You are in PLAN mode",
        "Behavior contract",
        "recommended: true",
        "EXACTLY ONE option",
        "set_status: in_progress",
        "Default body sections",
        "old_content",
        "Existing plan body",
        "spawns read-only explorer subagents",
        "1–4 questions per call",
    ] {
        assert!(
            !s.contains(restated),
            "write-plans 不应复述常驻层已声明的内容: {restated:?}"
        );
    }

    // 两条压缩指针行：只说“何时用”，参数细节指向 schema。
    assert!(s.contains("exactly one recommended option"));
    assert!(s.contains("only under the conditions its description lists"));

    // 历史文案不得回归。
    assert!(!s.contains("requested plan/proposal creation or revision"));
    assert!(!s.contains("Do NOT emit a plan/proposal as prose"));
    assert!(!s.contains("Read this before starting planning in Tomcat."));
    assert!(!s.contains("Loading this skill neither enters PLAN mode"));
}

#[test]
fn write_plans_and_reviewer_carry_anti_over_design_rules() {
    let planner = FINAL_CHECK.split_whitespace().collect::<Vec<_>>().join(" ");
    for rule in [
        "## Avoid over-design",
        "Keep the design elegant while strictly avoiding over-design.",
        "in functionality or in tests",
        "acceptance case derived from the user's requirements",
        "search the project for reusable code or infrastructure first",
        "Think through what exists, what is missing, and whether direct reuse or a minimal extension can satisfy the confirmed requirements",
        "using concrete files, symbols, or tests as evidence",
        "Prefer reuse or a minimal extension when it suffices",
    ] {
        assert!(planner.contains(rule), "write-plans must contain {rule:?}");
    }
    assert!(planner
        .to_ascii_lowercase()
        .contains("locks or versioning without a demonstrated concurrency or data-integrity need"));
    assert!(!planner.contains("for a single-user local workflow"));

    // The compact reviewer states the principle; detailed reuse/TDD checks live in the skill.
    let reviewer = load(PromptKey::ReviewerPlan);
    assert!(reviewer.contains("杜绝过度设计"));
    assert!(reviewer.contains("in functionality or in tests"));
    assert!(load(PromptKey::ReviewerPlanBrief).contains("over-design"));
}

#[test]
fn write_plans_keeps_over_design_reasoning_internal() {
    let checks = FINAL_CHECK
        .split_once("## Avoid over-design\n")
        .expect("over-design checks exist")
        .1
        .split_once("## Execution readiness\n")
        .expect("execution readiness remains a separate section")
        .0;
    assert!(checks.contains("Keep the over-design checks and reasoning process out of user-facing explanations and the plan; incorporate only their conclusions into the solution."));
    assert!(checks.contains("Think through what exists, what is missing, and whether direct reuse or a minimal extension can satisfy the confirmed requirements"));
    assert!(checks.contains("search the project for reusable code or infrastructure first"));
    assert!(checks.contains("using concrete files, symbols, or tests as evidence"));
    assert!(checks.contains("Prefer reuse or a minimal extension when it suffices"));
    assert!(!checks.contains("State what exists, what is missing"));
    let deletion = checks
        .lines()
        .find(|line| line.starts_with("3. Before finishing any plan change"))
        .expect("over-design deletion check exists");
    assert_eq!(deletion, "3. Before finishing any plan change (the first draft, each revision, and the content you add after the plan review returns), perform a deletion pass and remove over-designed items and their related content.");
}

#[test]
fn write_plans_and_reviewer_check_execution_readiness() {
    let planner = FINAL_CHECK.split_whitespace().collect::<Vec<_>>().join(" ");
    for rule in [
        "## Execution readiness",
        "Identify potential issues in advance and clarify them with `ask_question` during planning; do not wait until execution to ask.",
        "Prefer paths without people",
        "Ensure no human intervention is required during execution",
        "Do not re-ask within approved boundaries",
        "the over-design rules apply",
    ] {
        assert!(planner.contains(rule), "write-plans must contain {rule:?}");
    }
    // The reviewer brief flags this risk without duplicating the skill's checklist.
    assert!(load(PromptKey::ReviewerPlanBrief).contains("execution-readiness gaps"));
}

#[test]
fn executor_prompt_renders_plan_id() {
    let rendered = render(
        PromptKey::ExecutorReminderFmt,
        &[("plan_id", "plan_demo_aaaa1111")],
    );
    assert!(rendered.contains("plan_demo_aaaa1111"));
    assert!(rendered.contains("`start_plan` result"));
    assert!(rendered.contains("update_plan"));
    assert!(rendered.contains("off-limits"));
    assert!(rendered.contains("content` is frozen"));
    assert!(rendered.contains("evidence"));
}

#[test]
fn executor_prompt_points_final_acceptance_to_verify_skill() {
    let rendered = load(PromptKey::ExecutorReminderFmt);
    assert!(rendered.contains("## Finishing and verifying"));
    assert!(!rendered.contains("[gate]"));
    assert!(!rendered.contains("green_build"));
}

#[test]
fn verification_prompt_requires_separating_regressions_from_pre_existing_failures() {
    let s = load(PromptKey::SystemVerification);
    assert!(s.contains("separate new regressions caused by your change"));
    assert!(s.contains("pre-existing failures and environment failures"));
    assert!(s.contains("never let one block verification of your own change"));
}

#[test]
fn verification_prompt_points_ui_changes_to_verify_skill() {
    let s = load(PromptKey::SystemVerification);
    assert!(s.contains("frontend, or VS Code webview changes"));
    assert!(s.contains("verify\nskill's UI acceptance guidance"));
    assert!(s.contains("PNG plus ARIA snapshot"));
    assert!(!s.contains("green-build evidence"));
}

#[test]
fn verification_and_write_plans_keep_focused_and_acceptance_roles_separate() {
    let verification = load(PromptKey::SystemVerification);
    let planner = PLAN_STRUCTURE;

    assert!(
        verification.contains("Mid-work (including EXEC before final close-out): focused checks")
    );
    assert!(verification.contains("Final acceptance: once, when finishing the change or delivery"));
    assert!(verification.contains("Load the verify skill\n  (`load_skill(verify)`) and follow it"));
    assert!(!verification.contains("green_build_evidence"));

    assert!(planner.contains("one final todo with `kind=acceptance`"));
    assert!(planner.contains("intermediate verification todos use `kind=work`"));
    assert!(planner.contains("at most one `kind=acceptance`"));
    assert!(planner.contains("| `## Acceptance` | MUST |"));
    assert!(planner.contains("observable overall completion conditions"));
    assert!(planner.contains("expected impact radius"));
    assert!(planner.contains("not\nto the number of todos"));
}

#[test]
fn verify_skill_requires_every_final_screenshot_in_the_delivery() {
    let skill = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/skills/verify/SKILL.md"
    ));
    assert!(skill.contains("embed every final PNG"));
    assert!(skill.contains("failures included"));
    assert!(skill.contains("match the count before replying"));
    assert!(!skill.contains("the representative PNGs"));
}

/// Acceptance scope policy is written in the verify skill. Other prompts only
/// tell the executor to load it for final acceptance.
#[test]
fn acceptance_scope_policy_lives_only_in_the_verify_skill() {
    const VERIFY_SKILL: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/skills/verify/SKILL.md"
    ));
    let verification = load(PromptKey::SystemVerification);
    let planner = load(PromptKey::PlannerReminder);
    let executor = load(PromptKey::ExecutorReminderFmt);
    let plan_review_brief = load(PromptKey::ReviewerPlanBrief);
    let code_review_brief = load(PromptKey::ReviewerCodeBrief);

    let forbidden = [
        "complete check set",
        "scope proportional",
        "Scale the checks",
        "every project check",
        "full acceptance suite",
    ];
    let navigating_surfaces = [
        ("verification", verification),
        ("planner", planner),
        ("executor", executor),
        ("plan review brief", plan_review_brief),
        ("write-plans skill", WRITE_PLANS_SKILL),
        ("plan workflow", PLAN_WORKFLOW),
        ("plan structure", PLAN_STRUCTURE),
        ("writing standards", WRITING_STANDARDS),
        ("final check", FINAL_CHECK),
    ];
    for (name, text) in navigating_surfaces.iter().copied().chain([
        ("verify skill", VERIFY_SKILL),
        ("code review brief", code_review_brief),
    ]) {
        for phrase in forbidden {
            assert!(
                !text.contains(phrase),
                "{name} must not restate a superseded acceptance scope rule: {phrase:?}"
            );
        }
    }
    for (name, text) in navigating_surfaces {
        assert!(
            !text.contains("acceptance_commands"),
            "{name} must not resurrect the removed acceptance command contract"
        );
    }
    assert!(
        !code_review_brief.contains("acceptance_commands"),
        "code review brief must not mention removed acceptance-list duties"
    );

    let ladder_markers = ["Ladder:", "Reuse:", "L0 ", "L3 "];
    for marker in ladder_markers {
        assert!(
            VERIFY_SKILL.contains(marker),
            "verify skill must define {marker:?}"
        );
        for (name, text) in navigating_surfaces {
            assert!(
                !text.contains(marker),
                "{name} must navigate to the verify skill instead of restating {marker:?}"
            );
        }
    }
    assert!(verification.contains("review the diff against the plan"));

    let next_actions = [
        NextAction::Done,
        NextAction::HandOff {
            reason: "test",
            open_findings: vec![Finding::new("P1".into(), "test".into(), "test".into())],
        },
        NextAction::RunVerify,
        NextAction::ContinueWork {
            remaining_work: vec!["- work (pending)".into()],
        },
    ];
    for action in next_actions {
        let instruction = action.instruction();
        for phrase in forbidden {
            assert!(
                !instruction.contains(phrase),
                "NextAction instruction must not restate a superseded acceptance scope rule: {phrase:?}"
            );
        }
    }
}

#[test]
fn write_plans_preserves_heading_and_reader_contracts() {
    assert!(PLAN_STRUCTURE.contains(
        "`MUST`: Format each problem or requirement section heading as `Issue N: Description` or `Requirement N: Description`."
    ));
    assert!(PLAN_STRUCTURE.contains(
        "Use the equivalent labels in the plan's language; always include both the label and the number."
    ));
    assert!(PLAN_STRUCTURE.contains("需求部分不填写根本原因和佐证材料"));
    assert!(WRITING_STANDARDS.contains("以图（ASCII 图或 Mermaid 流程图）为主、文字为辅"));
    assert!(WRITING_STANDARDS.contains("所有文字输出都必须简明扼要、言简意赅"));
    assert!(
        WRITING_STANDARDS.contains("Typically, use ASCII for architecture, and Mermaid for flows")
    );
    assert!(PLAN_STRUCTURE
        .contains("The following six-column table is the only format for key decisions."));
    let prose_rules = WRITING_STANDARDS
        .split_once("### Prose Rules\n")
        .expect("prose rules exist")
        .1
        .trim_start();
    assert!(prose_rules.starts_with("- 总纲：简明扼要、言简意赅、说人话，不要写又臭又长的计划。"));
    for removed in [
        "define unfamiliar terms on first use",
        "use one consistent name for each concept",
        "not only in chat",
        "The following requirements apply to the plan document",
        "Assume the reader has no project background",
        "put its main point first",
    ] {
        assert!(
            !WRITING_STANDARDS.contains(removed),
            "writing standards must not restore the removed instruction: {removed}"
        );
    }
    for removed in [
        "Do not generate empty tables for inapplicable content",
        "Omitting an OPTION chapter does not mean omitting necessary information",
        "simple content may be combined",
        "| `### Implementation Locations` |",
        "| `### Deletion Review and Triggers for Reconsideration` |",
        "| `### Implementation and Verification Arrangements` |",
    ] {
        assert!(
            !PLAN_STRUCTURE.contains(removed) && !WRITING_STANDARDS.contains(removed),
            "write-plans must not restore the removed instruction: {removed}"
        );
    }
    assert!(PLAN_STRUCTURE.contains(
        "Key Decisions Table section must contain exactly one six-column table and no text outside the table."
    ));
    assert!(FINAL_CHECK.contains("Write the outcomes into the plan (decisions, blockers, consent), not an account of the checks."));
    for example in [
        "#### Architecture: responsibilities and boundaries",
        "#### Sequence: saving, failure, and retry",
        "#### UI: layout, controls, and feedback",
    ] {
        assert!(
            WRITING_STANDARDS.contains(example),
            "missing diagram example: {example}"
        );
    }
    assert!(FINAL_CHECK.contains("## Reader check:"));
    assert!(FINAL_CHECK.contains("does not require another model call or review workflow"));
    assert!(WRITE_PLANS_SKILL.contains(concat!(
        "3. Start writing the plan.\n",
        "4. After writing the plan, read [Final Check](references/final-check.md) and complete all checks."
    )));
    assert!(!WRITE_PLANS_SKILL.contains("# Final Check"));
    assert!(PLAN_STRUCTURE.contains("(final-check.md#avoid-over-design)"));
    assert!(!PLAN_STRUCTURE.contains("../SKILL.md#avoid-over-design"));
}

#[test]
fn write_plans_clarifies_issues_early_and_routes_readiness_records_to_optional_chapters() {
    let placement =
        "Place these records in an optional chapter of the Plan, not in its opening overview.";
    let clarification = FINAL_CHECK
        .lines()
        .find(|line| line.starts_with("1. Identify potential issues in advance"))
        .expect("early clarification check exists");
    let outcomes = FINAL_CHECK
        .lines()
        .find(|line| line.starts_with("Close gaps by investigating and deciding"))
        .expect("readiness outcome guidance exists");
    assert!(clarification.contains("clarify them with `ask_question` during planning"));
    assert!(clarification.ends_with("do not wait until execution to ask."));
    for retained in [
        "2. Prefer paths without people. Reuse equivalent automation without weakening acceptance; agree unavoidable human steps during planning.",
        "3. Walk it through. Ensure no human intervention is required during execution.",
        "4. Honor recorded consent. Do not re-ask within approved boundaries. Ask again only for uncovered actions or material changes to the agreed risk, target, or scope.",
    ] {
        assert!(FINAL_CHECK.contains(retained));
    }
    assert!(!FINAL_CHECK.contains("Verify premises."));
    assert!(!FINAL_CHECK.contains("Decide foreseeable branches now."));
    assert!(outcomes.contains(placement));
}

#[test]
fn write_plans_chapter_table_and_skeletons_keep_distinct_nested_sections() {
    let rows: Vec<_> = PLAN_STRUCTURE
        .lines()
        .filter_map(|line| {
            let mut cells = line.strip_prefix('|')?.split('|');
            Some((cells.next()?.trim(), cells.next()?.trim()))
        })
        .collect();
    let expected = [
        (
            "`## Issue N: Description` / `## Requirement N: Description`",
            "MUST",
        ),
        (
            "`### Problem Symptoms` / `### Requirement Description`",
            "MUST",
        ),
        ("`### Root Cause and Evidence`", "MUST (issues only)"),
        ("`### Solution`", "MUST"),
        ("`#### Solution Explanation`", "MUST"),
        ("`#### UI Mockup`", "OPTION"),
        ("`### Key Decisions Table`", "MUST"),
        ("`### Test Cases`", "MUST"),
        ("Other optional chapters", "OPTION"),
        ("`## Acceptance`", "MUST"),
    ];
    assert!(
        rows.windows(expected.len()).any(|rows| rows == expected),
        "chapter rows must preserve heading levels, order, and conditional requirements"
    );
    assert!(PLAN_STRUCTURE.contains("`OPTION`: add a separate chapter as needed."));
    assert!(
        PLAN_STRUCTURE.contains("Add a chapter only for content that no required section can hold")
    );
    assert!(PLAN_STRUCTURE.contains("UI 原型是方案下的独立子章节，仅在需要时添加。"));
    assert!(PLAN_STRUCTURE.contains("Other optional chapters -> Acceptance -> Todos Board"));
    for rule in [
        "Chapter Title (English Canonical Name)",
        "Bold text and list items are not substitutes for headings.",
        "Keep every required subsection, even in a small plan.",
        "Omit this section for requirements.",
        "问题解释，必要时附上图示",
        "图里讲清的流程不再用文字复述",
        "Include the six-column table from §2.2.",
    ] {
        assert!(PLAN_STRUCTURE.contains(rule), "missing rule: {rule}");
    }
    // The wrapper chapters were flattened away; each problem is now top level.
    for removed in [
        "## Solution Breakdown and Implementation",
        "### Solution Overview",
        "For issues, include prose and add an ASCII diagram as needed.",
        "Solution Explanation includes an ASCII diagram and prose.",
        "From §2.3",
        "from §2.3",
        "using §2.4",
    ] {
        assert!(
            !PLAN_STRUCTURE.contains(removed),
            "flattened heading must not return: {removed}"
        );
    }
    assert!(
        !PLAN_STRUCTURE
            .lines()
            .filter(|line| line.starts_with('|'))
            .any(|row| row.contains("ASCII")),
        "the chapter table specifies the diagram's purpose, not its medium"
    );
    // This is the structural diagram, not a snapshot of the explanatory prose.
    assert!(PLAN_STRUCTURE.contains(concat!(
        "Issue N: Description                  Requirement N: Description\n",
        "├─ Problem Symptoms                   ├─ Requirement Description\n",
        "├─ Root Cause and Evidence            ├─ Solution\n",
        "├─ Solution                           │  ├─ Solution Explanation\n",
        "│  ├─ Solution Explanation            │  └─ UI Mockup (as needed)\n",
        "│  └─ UI Mockup (as needed)            ├─ Key Decisions Table\n",
        "├─ Key Decisions Table                └─ Test Cases\n",
        "└─ Test Cases\n",
    )));
    // Language rules are one statement at the end, not an enumerated heading list.
    let titles_at = PLAN_STRUCTURE
        .find("## 3. Plan-language Titles\n")
        .expect("plan-language section exists");
    let test_cases_at = PLAN_STRUCTURE
        .find("### 2.3 Test Cases")
        .expect("test cases section exists");
    assert!(
        titles_at > test_cases_at,
        "plan-language rules must come after every writing section"
    );
    let titles = &PLAN_STRUCTURE[titles_at..];
    assert!(
        titles.contains("Write every chapter title and table column header in the plan's language")
    );
    assert!(titles.contains("a Chinese plan uses Chinese throughout"));
    assert!(titles.contains("never translate, rename, or duplicate them"));
    assert!(PLAN_STRUCTURE.contains("维度 | 关注点 | 决策 | 理由与取舍 | 说人话解释 | 备注"));
    for removed in [
        "### 问题现象",
        "### 需求背景",
        "### 方案讲解",
        "关键决策清单",
    ] {
        assert!(
            !PLAN_STRUCTURE.contains(removed),
            "headings must not be enumerated again: {removed}"
        );
    }
    for removed in [
        "## 3. Simplifying Small Changes",
        "this heading-only skeleton for a small issue",
        "This example omits an unnecessary UI Mockup",
        "Follow These Names Exactly",
    ] {
        assert!(
            !PLAN_STRUCTURE.contains(removed),
            "redundant restatement must not return: {removed}"
        );
    }
}

#[test]
fn plan_review_prompt_challenges_the_design_without_becoming_a_gate() {
    let s = load(PromptKey::ReviewerPlan);
    let normalized = s.split_whitespace().collect::<Vec<_>>().join(" ");
    for rule in [
        "challenge the design itself from first principles",
        "does the architecture actually hold up",
        "is the solution as simple",
        "elegant as the problem allows",
    ] {
        assert!(normalized.contains(rule), "missing reviewer rule: {rule}");
    }
    for (finding, severity) in [
        ("Report gaps", "suggestion"),
        ("Flag over-design", "issues"),
    ] {
        let instruction = s
            .lines()
            .find(|line| line.contains(finding))
            .expect("reviewer must classify the finding");
        assert!(instruction.contains(&format!("`{severity}`")));
    }
    assert!(s.contains("Your output is advisory"));
    assert!(s.contains("you do not gate or approve downstream workflow steps"));
    let output = s.split_once("<review>\n").expect("review output exists").1;
    assert!(!output.contains("verdict:"));
}

#[test]
fn plan_review_brief_lists_risks_without_deleted_rule_references() {
    let brief = load(PromptKey::ReviewerPlanBrief);
    let risks = brief
        .lines()
        .find(|line| line.starts_with("- Flag risks"))
        .expect("review brief must list risks");
    assert_eq!(risks, "- Flag risks (unclear acceptance criteria, missing dependencies, oversized todos, execution-readiness gaps, over-design, etc.).");
    for removed in [
        "apply the execution-readiness rule",
        "apply the over-design rule",
        "apply the rewrite rule",
        "stacked conditions",
        "`concern`",
    ] {
        assert!(!brief.contains(removed), "removed brief text: {removed}");
    }
    assert!(brief.contains("Report a missing item as `issues`"));
    assert_eq!(brief.matches("`issues`").count(), 2);
    assert!(load(PromptKey::ReviewerPlan).contains("severity: issues|suggestion"));
}

#[test]
fn paged_reading_encourages_sufficient_context_without_forbidding_full_reads() {
    let s = load(PromptKey::SystemPagedReading);
    assert!(s.contains("[Tool result persisted: <path>]"));
    // Storage location does not determine the scope needed to understand a file.
    assert!(!s.contains("Do NOT re-read the whole persisted result"));
    assert!(!s.contains("Do NOT re-read the entire file"));
    assert!(s.contains("one read costs one round-trip no matter how"));
    assert!(s.contains("300-1200"));
    assert!(s.contains("Repeatedly reading 20-60 line windows"));
}

#[test]
fn parallel_tools_gives_a_number_and_a_counter_example() {
    let s = load(PromptKey::SystemParallelTools);
    assert!(s.contains("4-8 independent read-only calls in one response"));
    assert!(
        s.contains("Five consecutive turns that each contain a single `read` is a failure mode")
    );
}

#[test]
fn write_plans_and_executor_gate_dispatch_agent_on_its_catalog_criteria() {
    let planner = PLAN_WORKFLOW;
    let executor = load(PromptKey::ExecutorReminderFmt);

    // write-plans 只留一行指针，不再复述 dispatch_agent 的三条适用条件。
    assert!(planner.contains("only under the conditions its description lists"));
    assert!(!planner.contains("use it to survey several modules in parallel"));

    // PLAN 调查保持只读；主会话的两个项目内写入例外均不允许删除。
    assert!(planner.contains("Keep `bash` investigations read-only; do not modify business code"));
    assert!(
        planner.contains("`safety::enforce_write_path_policy` restricts file writes to plan files")
    );
    assert!(planner.contains("project-local exceptions for the main session: create or edit"));
    assert!(planner.contains("`.agents/scripts/` and planning materials under `.agents/other/`"));
    assert!(planner.contains("Neither exception allows deletion"));

    assert!(executor.contains(
        "survey several modules in parallel and return findings instead of raw file contents"
    ));
    assert!(executor.contains(
        "but use `dispatch_agent` only when the criteria in its tool description are satisfied"
    ));
    assert!(!executor.contains(". but Use `dispatch_agent`"));
}

#[test]
fn dispatch_agent_is_described_rather_than_listed_bare() {
    let planner = PLAN_WORKFLOW;
    let executor = load(PromptKey::ExecutorReminderFmt);

    // write-plans 用一行指针交代“何时值得派”，而不是把工具名塞进一串名字里。
    assert!(
        planner.contains("A wide read-only survey"),
        "plan workflow 应说明 dispatch_agent 适用于什么场景"
    );
    assert!(
        executor.contains("read-only explorer subagents"),
        "executor 应说明 dispatch_agent 是什么，而不是把它塞进一串工具名里"
    );
    for (label, text) in [("plan workflow", planner), ("executor", executor)] {
        assert!(
            !text.contains("`dispatch_agent`and"),
            "{label} 里的缺空格笔误应已修掉"
        );
    }
}

/// 幽灵工具守卫：模板里以反引号标出的工具名必须真的存在于 `BUILTIN_TOOL_CATALOG`。
///
/// 上一轮 `dispatch_agent` 就是这么混进 planner 提示词的 —— 提示词里写着，运行时
/// 根本没有，模型每次照做都会撞上一个不存在的工具。
#[test]
fn every_tool_named_in_a_template_exists_in_the_catalog() {
    /// 反引号里的非工具标识符：字段名、枚举值、外部命令。
    const NON_TOOL_IDENTIFIERS: &[&str] = &[
        "worker", // plan todo assignment field
        "aborted",
        "acceptance",
        "acceptance_commands",
        "applied_changes",
        "block",
        "cancelled",
        "cd",
        "changes_summary",
        "code_review",
        "code_review_pass",
        "completed",
        "concern",
        "content",
        "cwd",
        "draft", // todos document body
        "evidence",
        "exit_code",
        "fail",
        "false",
        "finished",
        "goal",
        "green_build_pass",
        "in_progress",
        "issues",
        "log_path",
        "message_arrived", // task_output wake reason
        "next_offset",
        "next_step",
        "none",
        "partial",
        "pass",
        "plan_id",
        "plan_ref",
        "pytest",
        "rg",
        "set_status", // todos operation, like upsert
        "since",
        "suggestion",
        "task_id",
        "todo_kind",
        "upsert",
        "verdict",
        "wait_ms",
        "work",
        "workspace_roots",
    ];

    fn collect_prompt_files(
        dir: &std::path::Path,
        extension: &str,
        out: &mut Vec<std::path::PathBuf>,
    ) {
        for entry in std::fs::read_dir(dir).expect("prompt directory readable") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect_prompt_files(&path, extension, out);
            } else if path.extension().is_some_and(|ext| ext == extension) {
                out.push(path);
            }
        }
    }

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect_prompt_files(&root.join("src/core/prompts/templates"), "txt", &mut files);
    collect_prompt_files(&root.join("assets/skills/write-plans"), "md", &mut files);
    assert!(!files.is_empty(), "should have found prompt files");

    let mut checked: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("template readable");
        for token in text.split('`').skip(1).step_by(2) {
            let is_bare_identifier = !token.is_empty()
                && token.starts_with(|c: char| c.is_ascii_lowercase())
                && token
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !is_bare_identifier || NON_TOOL_IDENTIFIERS.contains(&token) {
                continue;
            }
            assert!(
                crate::core::tools::contract::catalog::builtin_tool_by_name(token).is_some(),
                "{}: `{token}` 看起来像工具名，但 BUILTIN_TOOL_CATALOG 里没有它。\n                 要么这个工具不存在（幽灵工具，删掉或去实现它），\n                 要么它其实是字段名/枚举值，请加进 NON_TOOL_IDENTIFIERS。",
                file.display()
            );
            checked.insert(token.to_string());
        }
    }

    // 扫描器自己也要被扫描：抽不出 token 的实现同样会「全部通过」。
    for expected in ["read", "edit", "update_plan", "dispatch_agent"] {
        assert!(
            checked.contains(expected),
            "扫描器没有从模板里抽出 `{expected}`，说明它没在真正工作"
        );
    }
}

#[test]
fn background_shell_prompt_mentions_finished_tag() {
    let s = load(PromptKey::SystemBackgroundShellMonitor);
    assert!(s.contains("<background-task-finished"));
    assert!(s.contains("task_output"));
    assert!(s.contains("wakeReason"));
    assert!(s.contains("5 seconds to 10 minutes"));
    assert!(s.contains("Read `content`, `finished`, `exit_code`, and `wakeReason` together"));
    assert!(s.contains("Do not mindlessly loop forever"));
    assert!(
        !s.contains("Call `task_output(block=true)` again with the same `since` to keep waiting.")
    );
}

#[test]
fn workspace_context_template_starts_with_workspace_and_has_no_time_placeholder() {
    let s = load(PromptKey::SystemWorkspaceContext);
    assert!(s.starts_with("Agent workspace directory (agent_workspace_dir):"));
    assert!(!s.contains("{now}"));
    assert!(!s.contains("Current date and time"));
    assert!(s.contains("{agent_workspace_dir}"));
    assert!(s.contains("{agent_trail_dir}"));
}

#[test]
fn tool_instructions_template_uses_guidelines_placeholder_not_inline_rules() {
    let s = load(PromptKey::SystemToolInstructions);
    // 跨工具规则已下沉到 catalog.prompt_guidelines，模板只留框架句 + 占位符。
    assert!(
        s.contains("{tool_guidelines}"),
        "tool_instructions 应保留 {{tool_guidelines}} 占位符"
    );
    // 防双份复活：逐工具规则不得再内联在模板里。
    assert!(!s.contains("read(hashline=true) -> hashline_edit"));
    assert!(!s.contains("grep/find/ls -R"));
    assert!(!s.contains("Only claim you can access"));
}

#[test]
fn output_conventions_template_mentions_clickable_paths_and_forbidden_uris() {
    let s = load(PromptKey::SystemOutputConventions);
    assert!(s.contains("inline code"));
    assert!(s.contains("clickable file link"));
    assert!(s.contains("![mockup](docs/mockup.png)"));
    assert!(s.contains("use `![alt](path)` only"));
    assert!(s.contains("src/app.ts:42"));
    assert!(s.contains("src/app.ts:42:7"));
    assert!(s.contains("src/app.ts:59-103"));
    assert!(s.contains("src/app.ts#L9"));
    assert!(s.contains("workspace-relative path"));
    assert!(s.contains("Button.tsx"));
    assert!(s.contains("ChatMarkdown.tsx:172"));
    assert!(s.contains("http:"));
    assert!(s.contains("https:"));
    assert!(s.contains("data:"));
    assert!(s.contains("blob:"));
    assert!(s.contains("file://"));
    assert!(s.contains("vscode://"));
    assert!(s.contains("【F:path†L1-L2】"));
}

#[test]
fn core_identity_has_operating_principles_and_tool_lines_placeholder() {
    let s = load(PromptKey::SystemCoreIdentity);
    assert!(s.contains("coding assistant"));
    assert!(s.contains("{tool_lines}"));
    assert!(s.contains("Operating principles:"));
    assert!(s.contains("Evidence first"));
    assert!(s.contains("Act, don't over-ask"));
    assert!(s.contains("no fabrication"));
    assert!(s.contains("first principles"));
    // #7 人话/ASCII 与 #8 UI 现常驻 core_identity。
    assert!(s.contains(
        "all written output must be clear enough for a complete beginner to understand."
    ));
    assert!(s.contains("ASCII diagram"));
    assert!(s.contains("Put user experience first"));
}

#[test]
fn parallel_tools_template_guides_batching() {
    let s = load(PromptKey::SystemParallelTools);
    assert!(s.contains("Parallel tool calls"));
    assert!(s.contains("single response"));
    assert!(s.contains("depends on"));
}

#[test]
fn verification_template_contains_shared_discovery_and_reporting_rules() {
    let s = load(PromptKey::SystemVerification);
    assert!(s.contains("real completion"));
    assert!(s.contains("Never fabricate"));
    assert!(s.contains("ordinary CHAT changes"));
    assert!(s.contains("focused quick check proportional"));
    assert!(s.contains("In PLAN or EXEC"));
    assert!(s.contains("mode reminder and active plan"));
    assert!(s.contains("do not rerun the same command unchanged"));
    assert!(s.contains("`task_output`"));
    assert!(s.contains("`task_stop`"));
    assert!(s.contains("start as specific as possible"));
    for phase in ["P0:", "P1:", "P2:", "P3:", "P4:", "P5:"] {
        assert!(s.contains(phase), "verification should contain {phase}");
    }
    assert!(s.contains("separate new regressions caused by your change"));
    assert!(!s.contains("Mini verification"));
    assert!(s.contains("Cargo.toml"));
    assert!(s.contains("whole-workspace `npm test`, `cargo test`, or `pytest`"));
}

#[test]
fn negative_assertion_prompt_present() {
    let s = load(PromptKey::SystemVerification);
    assert!(s.contains("unfounded assertions are strictly prohibited."));
    assert!(s.contains("Rationalizing is a trigger"));
    assert!(s.contains("Cheapest evidence first"));
    assert!(s.contains("Negative claims need evidence"));
    assert!(s.contains("UNVERIFIED: could not find X"));
}

#[test]
fn write_plans_preserves_decomposition_and_test_design() {
    const TODO_POLICY: &str = concat!(
        "Decompose thoroughly. For non-trivial work, break the work into one or more milestones,\n",
        "then precisely break each milestone down into detailed todos so nothing is missed and over-decomposition is avoided.\n",
        "However, for a simple, single-surface change, a flat linear todo list is sufficient."
    );
    assert!(PLAN_WORKFLOW.contains(TODO_POLICY));
    assert!(!PLAN_WORKFLOW.contains("Err on the side"));
    assert!(!PLAN_WORKFLOW.contains("of more, smaller items"));
    assert!(PLAN_STRUCTURE.contains("unit, integration, and E2E coverage"));
    assert!(PLAN_STRUCTURE.contains("where each layer catches a\n  distinct failure type"));
    assert!(PLAN_STRUCTURE.contains("Source commands from the user, project rules, manifests"));
    assert!(WRITING_STANDARDS.contains("first principles"));
    assert!(WRITING_STANDARDS.contains("ASCII 图或 Mermaid 流程图"));
    assert!(!WRITING_STANDARDS.contains("(ASCII diagram)"));
    assert!(WRITING_STANDARDS.contains("Put user experience first"));
}

/// Core identity and code review share design/UI principles; plan review uses
/// compact Chinese principles. Plan structure remains owned by the skill.
#[test]
fn standards_6_7_8_follow_shared_and_role_specific_contracts() {
    const S6: &str = "Reason from first principles: when planning or coding, work out the architecture and implementation from first principles, follow best practices, pursue the most elegant solution, and dare to overturn a flawed technical design rather than patch around it.";
    const S8: &str = "Put user experience first: when a task involves UI, design it from the user's experience and above all follow the existing UI design conventions of the user's project.";
    const OLD_PLAN_SOLUTION_CONTRACT: &str = "Every Solution must contain an explanation of the solution (ASCII diagram plus text) and a key decisions checklist written in plain language.";
    const OLD_UI_CONTRACT: &str =
        "If it changes UI, it must also contain an ASCII UI diagram showing the proposed result.";

    let identity = load(PromptKey::SystemCoreIdentity);
    let planner = load(PromptKey::PlannerReminder);
    let reviewer_plan = load(PromptKey::ReviewerPlan);
    let reviewer_code = load(PromptKey::ReviewerCode);
    for (label, sentence) in [("S6", S6), ("S8", S8)] {
        assert!(
            identity.contains(sentence),
            "{label} 应逐字出现在 core_identity"
        );
        assert!(
            reviewer_code.contains(sentence),
            "{label} 应逐字出现在 reviewer_code"
        );
    }
    for principle in [
        "从第一性原理出发",
        "允许推翻不合理的设计",
        "保证设计优雅和高性能",
        "杜绝过度设计",
    ] {
        assert!(
            reviewer_plan.contains(principle),
            "missing plan-review principle: {principle}"
        );
    }

    assert!(!identity.contains(
        "Assume the reader knows nothing about the problems or code involved, and clearly explain all relevant background."
    ));
    let common_explanation_rules = [
        "Explain problems and technical solutions in a way that is easy to read and understand:",
        "Combine visuals and text, leading with the visual (a plain ASCII diagram is enough) and keeping text in a supporting role; a picture is worth a thousand words, and all written output must be clear enough for a complete beginner to understand.",
        "When explaining a problem, solution, or plan, provide an overall ASCII diagram by default to show the big picture.",
    ];
    let complex_section_rule = "For a complex section, add a diagram to aid understanding; keep the explanation clear enough for a complete beginner (analogies are welcome) and avoid long-winded exposition.";
    for rule in common_explanation_rules
        .into_iter()
        .chain([complex_section_rule])
    {
        assert_eq!(
            identity.matches(rule).count(),
            1,
            "core_identity must preserve each explanation rule exactly once: {rule}"
        );
    }

    for (label, text) in [
        ("core_identity", identity),
        ("planner", planner),
        ("plan reviewer", reviewer_plan),
    ] {
        assert!(
            !text.contains("Do not explain problems or solutions using opaque jargon"),
            "{label} must not retain the removed jargon rule"
        );
        assert!(
            !text.contains("say it plainly"),
            "{label} must not retain the removed repetition rule"
        );
    }

    assert!(!reviewer_plan.contains("- Explain problems and technical solutions"));
    let review_brief = load(PromptKey::ReviewerPlanBrief);
    assert!(review_brief.contains("one final `kind=Acceptance` todo"));
    assert!(review_brief.contains("human-readable acceptance section"));
    for output_field in [
        "<review>",
        "findings:",
        "summary:",
        "changes_summary:",
        "applied_changes:",
        "</review>",
    ] {
        assert!(reviewer_plan.contains(output_field));
    }

    for plan_only in [
        "Give each problem or feature requirement its own self-contained section",
        "For a problem:",
        "For a feature requirement:",
        "Each \"Solution\" section must:",
        "Include, at a minimum, subsections for the solution explanation",
        "If it includes UI changes, use an ASCII diagram to show the proposed UI.",
        "State each decision in one precise sentence, followed by small gray text",
        "Each \"Test case checklist\" section must:",
        "Describe the test case design in words.",
        "Provide the paths of the test files to add or modify.",
        "When creating or updating a development plan, write the complete explanation into the plan itself rather than only replying in the chat.",
    ] {
        for (label, text) in [
            ("core_identity", identity),
            ("planner", planner),
            ("plan reviewer", reviewer_plan),
            ("code reviewer", reviewer_code),
        ] {
            assert!(
                !text.contains(plan_only),
                "{label} must not carry plan-specific explanation rules: {plan_only}"
            );
        }
    }

    assert!(!reviewer_plan.contains("jargon-free"));
    assert!(
        !reviewer_code.contains(OLD_PLAN_SOLUTION_CONTRACT),
        "reviewer_code must not carry the old plan-specific solution structure"
    );
    assert!(
        !reviewer_code.contains(OLD_UI_CONTRACT),
        "reviewer_code must not carry the old plan-specific UI structure"
    );
    assert!(
        !reviewer_code
            .contains("key decisions checklist: state each decision in one precise sentence"),
        "reviewer_code must not carry plan-specific key-decision structure"
    );
    assert!(
        !reviewer_code.contains("use an ASCII diagram to show the proposed UI"),
        "reviewer_code must not carry plan-specific UI structure"
    );
    assert!(!reviewer_code.contains("When creating or updating a development plan"));
    assert!(!reviewer_code.contains("exact files, symbols, or contracts to change"));
    assert!(
        !reviewer_code.contains("Explain in plain, jargon-free language"),
        "read-only code reviewer must not promise plan-file ASCII explanations"
    );
}

#[test]
fn verification_prompt_uses_p0_p5_evidence_without_ecosystem_specific_defaults() {
    let s = load(PromptKey::SystemVerification);
    for phase in ["P0:", "P1:", "P2:", "P3:", "P4:", "P5:"] {
        assert!(s.contains(phase), "executor should contain {phase}");
    }
    assert!(!s.contains("P6:"));
    assert!(s.contains("active plan or user request"));
    assert!(s.contains("nearest manifest"));
    assert!(s.contains("README, CONTRIBUTING, CI workflows"));
    assert!(s.contains("existing tests near the changed code"));
    assert!(s.contains("Never default to"));
    assert!(s.contains("whole-workspace `npm test`, `cargo test`, or `pytest`"));

    // Cargo.toml is one manifest example and cargo test appears only in the
    // cross-ecosystem prohibition; neither is a Rust-specific injected policy.
    assert!(s.contains("package.json, Cargo.toml, pyproject.toml"));
    assert!(!s.contains("Rust project"));
    assert!(!s.contains("Cargo workspace must"));
    assert!(!s.contains("run `cargo test` for Rust"));
}

#[test]
fn long_command_wait_expiry_keeps_same_task_without_unchanged_rerun_contract() {
    let verification = load(PromptKey::SystemVerification);
    let monitor = load(PromptKey::SystemBackgroundShellMonitor);

    assert!(verification.contains("foreground timeout or wait expires"));
    assert!(verification.contains("do not rerun the same command unchanged"));
    assert!(verification.contains("Inspect it with `task_output`"));
    assert!(monitor.contains("`task_id` + `log_path` immediately"));
    assert!(monitor.contains("task_output(task_id, since=..., block=true, wait_ms=...)"));
    assert!(monitor.contains("a progress check, **not** a failure"));
    assert!(monitor.contains("returned `next_offset`"));
    assert!(
        monitor.contains("use `task_stop` when stopping it is appropriate")
            || verification.contains("use `task_stop` when stopping it is appropriate")
    );
}

#[test]
fn write_plans_flattens_chapter_tree_and_omits_optional_templates() {
    assert!(!PLAN_STRUCTURE.contains("### 2.1 Solution Overview"));
    assert!(!PLAN_STRUCTURE.contains("Solution Overview"));
    assert!(!PLAN_STRUCTURE.contains("## Solution Breakdown and Implementation"));
    assert!(!PLAN_STRUCTURE.contains("### Glossary"));
    assert!(!PLAN_STRUCTURE.contains("##### "));
    assert!(!PLAN_STRUCTURE.contains("###### "));
    assert!(!PLAN_STRUCTURE.contains("Define terms on first use"));
    // Section numbers shift up once Solution Overview is gone.
    assert!(PLAN_STRUCTURE.contains("### 2.1 Local Skeleton"));
    assert!(PLAN_STRUCTURE.contains("### 2.2 Key Decisions"));
    assert!(PLAN_STRUCTURE.contains("### 2.3 Test Cases"));
    assert!(!PLAN_STRUCTURE.contains("§2.4"));
    for removed in [
        "### 3.3 Implementation and Verification Arrangements",
        "Milestones are delivery boundaries",
        "verification batches are shared build/test boundaries",
        "The following is an optional verification-batch format:",
    ] {
        assert!(
            !PLAN_STRUCTURE.contains(removed),
            "removed template: {removed}"
        );
    }

    // Removing optional plan templates must not remove shared execution rules.
    let verification = load(PromptKey::SystemVerification);
    assert!(verification
        .contains("Do not schedule the same test family once per todo and again at the end"));
    assert!(verification
        .contains("Finish all related production and test edits before running that batch"));
    assert!(verification
        .contains("P0: commands and verification batches in the active plan or user request"));
    assert!(verification.contains("Prefer the project's own focused command and command order"));
}

#[test]
fn dynamic_time_regression_uses_plan_project_evidence_and_bounded_verification_contract() {
    let workspace = load(PromptKey::SystemWorkspaceContext);
    let verification = load(PromptKey::SystemVerification);
    let executor = load(PromptKey::ExecutorReminderFmt);

    assert!(!workspace.contains("{now}"));
    assert!(!workspace.contains("Current date and time"));
    assert!(verification
        .contains("P0: commands and verification batches in the active plan or user request"));
    assert!(verification.contains("P1: injected project rules"));
    assert!(verification.contains("P2: the nearest manifest"));
    assert!(verification.contains("Never default to"));
    assert!(verification.contains("do not rerun the same command unchanged"));

    let cargo_test_mentions = executor.matches("cargo test").count()
        + verification.matches("cargo test").count()
        + workspace.matches("cargo test").count();
    assert_eq!(
        cargo_test_mentions, 1,
        "Cargo test should appear only in the bounded anti-default example"
    );
}
