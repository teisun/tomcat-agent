//! # PathRule 与 PathRules 集合
//!
//! `PathRule` 是对单条 path 规则的内存表示，支持两种匹配模式：
//!
//! 1. **不含 glob 字符**（`* / ** / ?`）：规范化路径前缀比较（与 `workspace_roots` 一致）；
//! 2. **含 glob 字符**：用 `globset::GlobMatcher` 匹配字符串路径（用于 `~/.tomcat/agents/*/sessions` 等）。
//!
//! 序列化用 `serde rename_all = "snake_case"`：mode 写为 `"deny"` / `"readonly"`。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::infra::error::AppError;
use crate::infra::platform::{
    normalize_path, path_starts_with, to_slash, PATH_COMPARE_IGNORES_CASE,
};

use super::types::PathRuleMode;

/// 单条 path_rule（TOML 中 `[[primitive.path_rules]]` 的反序列化目标）。
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct PathRule {
    /// 路径模式：支持 `~` 前缀；不含 glob 字符时按规范化路径前缀匹配；
    /// 含 `* / ** / ?` 时按 globset 匹配。
    pub path: String,
    /// 模式：`Deny` 或 `Readonly`。
    pub mode: PathRuleMode,
}

impl PathRule {
    pub fn new(path: impl Into<String>, mode: PathRuleMode) -> Self {
        Self {
            path: path.into(),
            mode,
        }
    }

    /// 是否含 glob 字符（决定走 prefix 还是 globset 匹配）。
    pub fn has_glob(&self) -> bool {
        self.path.contains('*') || self.path.contains('?')
    }

    /// 把 `~` 展开为 home，返回展开后的字符串路径。
    pub fn expanded_path(&self) -> Result<String, AppError> {
        if self.has_glob() {
            // glob 用字符串匹配：仅展开 `~`。
            if let Some(rest) = self
                .path
                .strip_prefix('~')
                .and_then(|rest| rest.strip_prefix(std::path::is_separator))
            {
                let home = crate::infra::platform::home_dir().ok_or_else(|| {
                    AppError::Config("无法解析 home 目录用于 path_rule".to_string())
                })?;
                Ok(home.join(rest).to_string_lossy().into_owned())
            } else if self.path == "~" {
                let home = crate::infra::platform::home_dir().ok_or_else(|| {
                    AppError::Config("无法解析 home 目录用于 path_rule".to_string())
                })?;
                Ok(home.to_string_lossy().into_owned())
            } else {
                Ok(self.path.clone())
            }
        } else {
            // 走 normalize_path（处理 ~ + 相对 + symlink）。
            let p = normalize_path(&self.path)?;
            Ok(p.to_string_lossy().into_owned())
        }
    }

    pub fn matches(&self, target: &Path) -> bool {
        CompiledPathRule::new(self.clone()).matches(target)
    }

    /// Use the same literal prefix and glob dialect as the runtime matcher.
    pub fn validate(&self) -> Result<(), AppError> {
        self.parse_pattern().map(|_| ()).map_err(|e| {
            AppError::Config(format!(
                "invalid primitive.path_rules pattern {:?}: {e}",
                self.path
            ))
        })
    }

    fn parse_pattern(&self) -> Result<(PathBuf, Option<globset::Glob>), globset::Error> {
        let pattern = CompiledPathRule::expand_tilde(self);
        let (anchor, suffix) = CompiledPathRule::split_pattern(&pattern, self.has_glob());
        let glob = suffix
            .map(|pat| {
                globset::GlobBuilder::new(&to_slash(pat))
                    .case_insensitive(PATH_COMPARE_IGNORES_CASE)
                    .build()
            })
            .transpose()?;
        Ok((PathBuf::from(anchor), glob))
    }
}

/// The matcher has no authorization state. Resolve the rule's literal prefix once per
/// snapshot so that moving a symlink between queries cannot move a stale read grant.
#[derive(Debug, Clone)]
pub struct CompiledPathRule {
    pub raw: PathRule,
    anchor: PathBuf,
    canonical_anchor: PathBuf,
    matcher: Option<Arc<globset::GlobMatcher>>,
    invalid: bool,
}

impl CompiledPathRule {
    pub fn new(raw: PathRule) -> Self {
        let parsed = raw.parse_pattern();
        let invalid = parsed.is_err();
        let (anchor, glob) = parsed.unwrap_or_default();
        let canonical_anchor = super::gate::canonicalize_with_existing_ancestor(&anchor);
        Self {
            raw,
            anchor,
            canonical_anchor,
            matcher: glob.map(|g| Arc::new(g.compile_matcher())),
            invalid,
        }
    }

    fn expand_tilde(raw: &PathRule) -> String {
        let mut pattern = raw.path.clone();
        if let Some(rest) = pattern.strip_prefix('~') {
            if rest.is_empty() || rest.starts_with(std::path::is_separator) || !raw.has_glob() {
                if let Some(home) = crate::infra::platform::home_dir() {
                    pattern = home
                        .join(rest.trim_start_matches(std::path::is_separator))
                        .to_string_lossy()
                        .into_owned();
                }
            }
        }
        pattern
    }

    fn split_pattern(pattern: &str, has_glob: bool) -> (&str, Option<&str>) {
        let first_meta = has_glob
            .then(|| {
                pattern.find(|c| {
                    matches!(c, '*' | '?' | '[' | '{') || (c == '\\' && !std::path::is_separator(c))
                })
            })
            .flatten();
        if let Some(first) = first_meta {
            let split = pattern[..first]
                .rfind(std::path::is_separator)
                .map_or(0, |i| i + 1);
            (&pattern[..split], Some(&pattern[split..]))
        } else {
            (pattern, None)
        }
    }

    pub fn mode(&self) -> PathRuleMode {
        if self.invalid {
            PathRuleMode::Deny
        } else {
            self.raw.mode
        }
    }

    pub fn refreshed(mut self) -> Self {
        self.canonical_anchor = super::gate::canonicalize_with_existing_ancestor(&self.anchor);
        self
    }

    /// Conservative disjointness check for external helpers that cannot consult the gate.
    pub(crate) fn may_intersect(&self, root: &Path) -> bool {
        self.invalid
            || [&self.anchor, &self.canonical_anchor].iter().any(|anchor| {
                !anchor.is_absolute()
                    || path_starts_with(&root.to_string_lossy(), &anchor.to_string_lossy())
                    || path_starts_with(&anchor.to_string_lossy(), &root.to_string_lossy())
            })
    }

    pub fn matches_canonical(&self, target: &Path) -> bool {
        if self.invalid {
            return true;
        }
        let Some(glob) = &self.matcher else {
            return path_starts_with(
                &target.to_string_lossy(),
                &self.canonical_anchor.to_string_lossy(),
            );
        };
        let matches = |anchor: &Path| {
            let path = to_slash(&target.to_string_lossy()).into_owned();
            let mut prefix = to_slash(&anchor.to_string_lossy())
                .trim_end_matches('/')
                .to_owned();
            let path = if PATH_COMPARE_IGNORES_CASE {
                prefix = prefix.to_lowercase();
                path.to_lowercase()
            } else {
                path
            };
            if anchor.as_os_str().is_empty() {
                glob.is_match(&path)
            } else {
                path.strip_prefix(&prefix)
                    .and_then(|s| s.strip_prefix('/'))
                    .is_some_and(|s| glob.is_match(s))
            }
        };
        matches(&self.canonical_anchor)
            || (self.anchor != self.canonical_anchor && matches(&self.anchor))
    }

    pub fn matches(&self, target: &Path) -> bool {
        self.matches_canonical(&super::gate::canonicalize_with_existing_ancestor(target))
    }
}
