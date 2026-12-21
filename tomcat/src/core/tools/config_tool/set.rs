//! `config_set` 工具实现与落盘辅助。

use std::path::Path;

use crate::core::permission::{PathRule, PermissionDecision};
use crate::core::tools::primitive::PrimitiveOperation;
use crate::infra::config::{
    append::append_bash_regex_to_disk, append_path_rule_to_disk, append_workspace_entry_to_disk,
    append_workspace_root_to_disk, environment_locked, load_config, with_config_lock, AppConfig,
    Selection, SelectionPatch, WorkspaceEntry,
};
use crate::infra::error::AppError;
use crate::infra::i18n::tr;
use crate::infra::platform::{normalize_path, write_file_atomic};

use super::allowlist;
use super::allowlist::Access;
use super::ConfigToolContext;
use crate::core::tools::web_search::{
    declarations::{effective_order, parse_declarations, SEARCH_POINT},
    types::{normalize_domain, WebSearchArgs, WebSearchRequest},
};

/// 工具触发的 plugin_id 标签——与 `tool_exec::AGENT_PLUGIN_ID` 区分，便于审计追溯
/// "这次 confirm 来自 config_set 工具"。
const CONFIG_TOOL_PLUGIN_ID: &str = "__config_tool__";

/// `config_set` 工具的返回载荷（序列化为 JSON 给 LLM）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ConfigSetOutcome {
    pub applied: bool,
    pub message: String,
}

/// 处理 `config_set` 工具调用。
///
/// 流程（plan §6.3 / §6.4）：
/// 1. 精确匹配键和写入类型，未登记或被环境锁定的字段拒绝写入。
/// 2. 数组字段：解析单元素 → confirm → `append_*_to_disk` 落盘
/// 3. 标量字段：解析新值 → confirm（diff 预览） → `with_config_lock` 替换 + 写盘
pub async fn config_set_impl(
    key: &str,
    value: &str,
    ctx: &ConfigToolContext,
) -> Result<ConfigSetOutcome, AppError> {
    if !allowlist::is_writable(key) {
        if let Some(suggestion) = allowlist::suggest(key) {
            return Err(AppError::Config(tr(
                "configTool.unknownKeySuggest",
                &[("key", key), ("suggestion", suggestion)],
            )));
        }
        return Err(AppError::Permission(tr(
            "configTool.writeDenied",
            &[("key", key)],
        )));
    }

    if environment_locked(key) {
        return Err(AppError::Permission(format!(
            "{key} is set by the environment"
        )));
    }
    let access = allowlist::access(key).expect("checked writable key");
    if allowlist::is_array_field(key)
        && (value.trim().is_empty()
            || serde_json::from_str::<serde_json::Value>(value)
                .is_ok_and(|v| v.is_array() || v.is_null()))
    {
        return Err(invalid(key));
    }
    match access {
        Access::Root | Access::Entry | Access::Rule | Access::Regex => {
            handle_array_append(key, value, access, ctx).await
        }
        Access::Model | Access::Effort => save_role(key, value.trim(), access, ctx).await,
        _ => save_setting(key, value.trim(), access, ctx).await,
    }
}

async fn handle_array_append(
    key: &str,
    value: &str,
    access: Access,
    ctx: &ConfigToolContext,
) -> Result<ConfigSetOutcome, AppError> {
    let preview = tr(
        "configTool.appendPreview",
        &[("key", key), ("value", value)],
    );

    match access {
        Access::Root => {
            let abs = parse_string_element(value)?;
            if abs.trim().is_empty() {
                return Err(invalid(key));
            }
            let normalized = normalize_path(&abs).map_err(|e| {
                AppError::Config(tr("configTool.pathInvalid", &[("detail", &e.to_string())]))
            })?;
            ensure_path_not_denied(ctx, &normalized)?;
            let abs_path = normalized.to_string_lossy().to_string();
            let suggested = Some(normalized.clone());
            let decision = ctx
                .confirmation
                .confirm_decision(
                    PrimitiveOperation::Write,
                    &preview,
                    CONFIG_TOOL_PLUGIN_ID,
                    None,
                    suggested,
                )
                .await?;
            if !decision.is_allow() {
                return Ok(ConfigSetOutcome {
                    applied: false,
                    message: "user_denied".into(),
                });
            }
            append_workspace_root_to_disk(&ctx.config_path, abs_path)?;
            Ok(ConfigSetOutcome {
                applied: true,
                message: tr("configTool.pathAllowed", &[("value", value)]),
            })
        }
        Access::Entry => {
            let entry: WorkspaceEntry = parse_json_element(value, "WorkspaceEntry")?;
            if !confirm(ctx, &preview).await? {
                return Ok(denied());
            }
            append_workspace_entry_to_disk(&ctx.config_path, entry)?;
            Ok(ConfigSetOutcome {
                applied: true,
                message: tr(
                    "configTool.appended",
                    &[("key", "workspace.entries"), ("value", value)],
                ),
            })
        }
        Access::Rule => {
            let rule: PathRule = parse_json_element(value, "PathRule")?;
            rule.validate()?;
            let rule_for_runtime = rule.clone();
            if !confirm(ctx, &preview).await? {
                return Ok(denied());
            }
            append_path_rule_to_disk(&ctx.config_path, rule)?;
            if let Some(gate) = ctx.gate.as_ref() {
                gate.grant_path_rule(rule_for_runtime);
            }
            Ok(ConfigSetOutcome {
                applied: true,
                message: tr("configTool.pathRules", &[("value", value)]),
            })
        }
        Access::Regex => {
            let regex_str = parse_string_element(value)?;
            if regex_str.trim().is_empty() {
                return Err(invalid(key));
            }
            let compiled = regex::Regex::new(&regex_str).map_err(|e| {
                AppError::Config(tr("configTool.regexInvalid", &[("detail", &e.to_string())]))
            })?;
            if !confirm(ctx, &preview).await? {
                return Ok(denied());
            }
            append_bash_regex_to_disk(&ctx.config_path, key, &compiled)?;
            Ok(ConfigSetOutcome {
                applied: true,
                message: tr(
                    "configTool.appended",
                    &[("key", key), ("value", &regex_str)],
                ),
            })
        }
        _ => Err(AppError::Config(tr(
            "configTool.appendUnsupported",
            &[("key", key)],
        ))),
    }
}

fn invalid(key: &str) -> AppError {
    AppError::Config(format!("Invalid value for {key}"))
}

async fn confirm(ctx: &ConfigToolContext, preview: &str) -> Result<bool, AppError> {
    Ok(ctx
        .confirmation
        .confirm_decision(
            PrimitiveOperation::Write,
            preview,
            CONFIG_TOOL_PLUGIN_ID,
            None,
            None,
        )
        .await?
        .is_allow())
}
fn denied() -> ConfigSetOutcome {
    ConfigSetOutcome {
        applied: false,
        message: "user_denied".into(),
    }
}

async fn save_role(
    key: &str,
    value: &str,
    access: Access,
    ctx: &ConfigToolContext,
) -> Result<ConfigSetOutcome, AppError> {
    use crate::core::llm::{admin::save_role_settings, ModelCatalog, ThinkingLevel};
    let role = Selection::TASKS
        .into_iter()
        .find(|r| r.keys().0 == key || r.keys().1 == key)
        .ok_or_else(|| invalid(key))?;
    let cfg = load_config(Some(&ctx.config_path)).map_err(|_| invalid(key))?;
    let setting_model = access == Access::Model;
    let mut patch = SelectionPatch::default();
    if setting_model {
        if value.is_empty() || value.contains("://") {
            return Err(invalid(key));
        }
        patch.model = Some(Some(value));
    } else {
        patch.effort = Some(Some(
            ThinkingLevel::parse(value).ok_or_else(|| invalid(key))?,
        ));
    }
    let id = if setting_model {
        Some(value.to_owned())
    } else {
        role.selected(&cfg)
    };
    let mut detail = tr("configTool.roleInherited", &[]);
    if let Some(id) = id {
        let catalog = ModelCatalog::load(&cfg).map_err(|_| invalid(key))?;
        let entry = catalog
            .lookup_explicit(id.trim())
            .map_err(|_| invalid(key))?;
        if let Some(Some(level)) = patch.effort {
            if !entry
                .supported_reasoning_levels
                .iter()
                .any(|v| ThinkingLevel::parse(v) == Some(level))
            {
                return Err(invalid(key));
            }
        }
        detail = format!("{} / {}", entry.provider, entry.id);
    }
    let task = match role {
        Selection::Utility => tr("configTool.titleTasks", &[]),
        Selection::Compaction
            if setting_model
                && cfg
                    .llm
                    .title_model
                    .as_deref()
                    .is_none_or(|v| v.trim().is_empty()) =>
        {
            format!(
                "{}; {}",
                tr("configTool.compactionTask", &[]),
                tr("configTool.titleTasks", &[])
            )
        }
        Selection::Compaction => tr("configTool.compactionTask", &[]),
        Selection::Child(r) => r.key().to_owned(),
        Selection::Main => return Err(invalid(key)),
    };
    if key == "subagents.plan_reviewer.thinking_level"
        && cfg.subagents.plan_reviewer.is_none()
        && cfg.reviewer.model_override.is_some()
    {
        detail.push_str(&tr("configTool.legacyReviewer", &[]));
    }
    let previous = super::config_get_impl(key, &cfg)?.to_string();
    let value = patch
        .effort
        .flatten()
        .map(|level| level.as_str())
        .unwrap_or(value);
    let preview = format!(
        "{}\n{task}: {detail}\n{}",
        tr(
            "configTool.replacePreview",
            &[("key", key), ("previous", &previous), ("value", value)]
        ),
        tr("configTool.roleTiming", &[])
    );
    if !confirm(ctx, &preview).await? {
        return Ok(denied());
    }
    save_role_settings(&cfg, &ctx.config_path, role, patch).map_err(|_| invalid(key))?;
    let message = match &ctx.refresh {
        Some(f) if f().is_ok() => tr("configTool.roleSaved", &[]),
        _ => tr("configTool.roleDeferred", &[]),
    };
    Ok(ConfigSetOutcome {
        applied: true,
        message,
    })
}

/// Rebuild the candidate from the latest document after confirmation. Never hold a lock across await.
async fn save_setting(
    key: &str,
    raw: &str,
    access: Access,
    ctx: &ConfigToolContext,
) -> Result<ConfigSetOutcome, AppError> {
    let proposed = prepare_setting(key, raw, access, ctx)?;
    let timing = match access {
        Access::Backend => tr("configTool.nextSearch", &[]),
        _ if ctx.service => tr("configTool.restartService", &[]),
        _ => tr("configTool.nextStart", &[]),
    };
    let preview = format!(
        "{}\n{}\n{timing}",
        tr(
            "configTool.replacePreview",
            &[
                ("key", key),
                ("previous", &proposed.previous),
                ("value", &proposed.display)
            ]
        ),
        proposed.notice
    );
    if !confirm(ctx, &preview).await? {
        return Ok(denied());
    }
    let result = with_config_lock(&ctx.config_path, || {
        let fresh = prepare_setting(key, raw, access, ctx)?;
        if access == Access::Plugin && fresh.notice != proposed.notice {
            return Err(invalid(key));
        }
        write_file_atomic(&ctx.config_path, fresh.rendered.as_bytes())?;
        if let (Some(order), Some(shared)) = (fresh.order, &ctx.search_order) {
            *shared.write() = Some(order);
        }
        Ok(fresh.display)
    })?;
    Ok(ConfigSetOutcome {
        applied: true,
        message: format!(
            "{} {timing}",
            tr("cli.config.set", &[("key", key), ("value", &result)])
        ),
    })
}

struct Candidate {
    rendered: String,
    previous: String,
    display: String,
    notice: String,
    order: Option<Vec<String>>,
}

fn prepare_setting(
    key: &str,
    raw: &str,
    access: Access,
    ctx: &ConfigToolContext,
) -> Result<Candidate, AppError> {
    use crate::ext::plugin::PluginCatalog;
    let bad = || invalid(key);
    let text = match std::fs::read_to_string(&ctx.config_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let mut doc: toml::Table = toml::from_str(&text).map_err(|_| bad())?;
    let before: AppConfig = toml::from_str(&text).map_err(|_| bad())?;
    let previous = super::config_get_impl(key, &before)?.to_string();
    let mut order = None;
    let mut notice = String::new();
    let catalog = || {
        match &ctx.workspace {
            Some(root) => PluginCatalog::discover(&before, root),
            None => PluginCatalog::discover_without_project(&before),
        }
        .map_err(|_| bad())
    };
    let (prefix, leaf) = key.rsplit_once('.').ok_or_else(bad)?;
    let mut table = &mut doc;
    for segment in prefix.split('.') {
        table = table
            .entry(segment)
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .ok_or_else(bad)?;
    }
    let next = match access {
        Access::Boolean => toml::Value::Boolean(raw.parse().map_err(|_| bad())?),
        Access::Integer => toml::Value::Integer(raw.parse().map_err(|_| bad())?),
        Access::Text if !raw.is_empty() => toml::Value::String(raw.into()),
        Access::Proxy => {
            let uri = reqwest::Url::parse(raw).map_err(|_| bad())?;
            if !matches!(uri.scheme(), "http" | "https")
                || !uri.has_host()
                || !uri.username().is_empty()
                || uri.password().is_some()
                || uri.path() != "/"
                || uri.query().is_some()
                || uri.fragment().is_some()
                || raw.contains(['@', '\\'])
                || raw
                    .split_once("://")
                    .is_none_or(|(_, s)| s.trim_end_matches('/').contains('/'))
            {
                return Err(bad());
            }
            notice = tr("configTool.proxyNotice", &[]);
            toml::Value::String(uri.origin().ascii_serialization())
        }
        Access::Backend | Access::Plugin | Access::Domain => {
            let mut value = parse_string_element(raw)?;
            if value.trim().is_empty() {
                return Err(bad());
            }
            let mut list: Vec<String> = match table.get(leaf) {
                None => vec![],
                Some(v) => v.clone().try_into().map_err(|_| bad())?,
            };
            match access {
                Access::Domain => {
                    value = normalize_domain(&value, key)
                        .map_err(|_| bad())?
                        .ok_or_else(bad)?;
                    if !value.split('.').all(|s| {
                        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    }) || list
                        .iter()
                        .any(|v| normalize_domain(v, key).ok().flatten().as_ref() == Some(&value))
                    {
                        return Err(bad());
                    }
                }
                Access::Backend => {
                    let (functions, _) = catalog()?.host_functions();
                    let entries = parse_declarations(
                        functions
                            .iter()
                            .find(|f| f.point == SEARCH_POINT)
                            .and_then(|f| f.metadata.as_ref()),
                    );
                    if !entries.iter().any(|e| e.id == value) {
                        return Err(bad());
                    }
                    list = effective_order(
                        before.tools.web_search.configured_backends().as_deref(),
                        &entries,
                    );
                }
                Access::Plugin => {
                    let plugins = catalog()?;
                    let plugin = plugins.get(&value).ok_or_else(bad)?;
                    notice = format!(
                        "{}: {:?} / {} ({})",
                        tr("configTool.pluginNotice", &[]),
                        plugin.manifest.name,
                        value,
                        plugin.source.as_str()
                    );
                }
                _ => unreachable!(),
            }
            if list.contains(&value) {
                return Err(bad());
            }
            list.push(value);
            if access == Access::Backend {
                order = Some(list.clone());
            }
            toml::Value::try_from(list).map_err(|_| bad())?
        }
        _ => return Err(bad()),
    };
    let display = next.to_string();
    table.insert(leaf.into(), next);
    let rendered = toml::to_string_pretty(&doc).map_err(|_| bad())?;
    let checked: AppConfig = toml::from_str(&rendered).map_err(|_| bad())?;
    crate::validate_config(&checked).map_err(|_| bad())?;
    if key == "serve.max_sessions" && checked.serve.max_sessions == 0 {
        return Err(bad());
    }
    if matches!(leaf, "freshness" | "country" | "language") && prefix == "tools.web_search" {
        let args: WebSearchArgs =
            serde_json::from_value(serde_json::json!({"query":"validation"})).map_err(|_| bad())?;
        WebSearchRequest::from_tool_args(args, &checked.tools.web_search).map_err(|_| bad())?;
    }
    Ok(Candidate {
        rendered,
        previous,
        display,
        notice,
        order,
    })
}

fn ensure_path_not_denied(ctx: &ConfigToolContext, path: &Path) -> Result<(), AppError> {
    let Some(gate) = ctx.gate.as_ref() else {
        return Ok(());
    };
    match gate.check(PrimitiveOperation::Read, &path.to_string_lossy())? {
        PermissionDecision::Deny { reason } => Err(AppError::Permission(tr(
            "configTool.pathDenied",
            &[("path", &path.display().to_string()), ("reason", &reason)],
        ))),
        _ => Ok(()),
    }
}

fn parse_string_element(value: &str) -> Result<String, AppError> {
    // 优先按 JSON 字符串解析（支持工具明确传 `"\"path\""`）；
    // 退化按裸字符串处理（兼容 LLM 传 `path` 不带引号）。
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(value) {
        if let Some(s) = v.as_str() {
            return Ok(s.to_string());
        }
    }
    Ok(value.to_string())
}

fn parse_json_element<T: serde::de::DeserializeOwned>(
    value: &str,
    type_name: &str,
) -> Result<T, AppError> {
    serde_json::from_str::<T>(value).map_err(|e| {
        AppError::Config(tr(
            "configTool.parseFailed",
            &[
                ("type", type_name),
                ("detail", &e.to_string()),
                ("value", value),
            ],
        ))
    })
}
