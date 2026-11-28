use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::infra::config::{get_work_dir, resolve_agent_trail_dir, resolve_project_resource_dir};
use crate::infra::error::AppError;
use crate::AppConfig;

use super::frontmatter::parse;
use super::model::{Skill, SkillDiagnostic, SkillSet, SkillSource};

const FRONTMATTER_READ_LIMIT_BYTES: usize = 4 * 1024;

pub fn skill_roots(
    cfg: &AppConfig,
    agent_workspace_dir: &Path,
) -> Result<Vec<(SkillSource, PathBuf)>, AppError> {
    Ok(vec![
        (
            SkillSource::Project,
            resolve_project_resource_dir(cfg, agent_workspace_dir)?.join("skills"),
        ),
        (
            SkillSource::Agent,
            resolve_agent_trail_dir(cfg)?.join("skills"),
        ),
        (SkillSource::Managed, get_work_dir(cfg)?.join("skills")),
    ])
}

/// Explicit host roots are absolute and readable; this does not grant tool access.
pub(crate) fn validate_connection_root(root: &Path) -> Result<(), AppError> {
    if !root.is_absolute() || std::fs::read_dir(root).is_err() {
        return Err(AppError::Config(format!(
            "skills directory must be an absolute readable directory: {}",
            root.display()
        )));
    }
    Ok(())
}

pub fn discover(cfg: &AppConfig, agent_workspace_dir: &Path) -> SkillSet {
    discover_with_connection(cfg, agent_workspace_dir, None)
}

/// Scan a controller's optional root first, without adding it to shared configuration.
/// Parsing, limits, disabled names and shadow diagnostics remain the ordinary workflow.
pub fn discover_with_connection(
    cfg: &AppConfig,
    agent_workspace_dir: &Path,
    connection_root: Option<&Path>,
) -> SkillSet {
    if !cfg.skills.enabled {
        return SkillSet::default();
    }

    let mut skill_set = SkillSet::default();
    let disabled = cfg
        .skills
        .disabled
        .iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect::<HashSet<_>>();

    let Ok(mut roots) = skill_roots(cfg, agent_workspace_dir) else {
        skill_set
            .warnings
            .push("skills_discovery_roots_failed".to_string());
        return skill_set;
    };

    if let Some(root) = connection_root {
        roots.insert(0, (SkillSource::Connection, root.to_path_buf()));
    }

    let mut scanned_candidates = 0usize;
    let mut hit_limit = false;
    for (source, root) in roots {
        if hit_limit {
            break;
        }
        scan_root(
            &root,
            source,
            &disabled,
            cfg.skills.max_skills,
            &mut scanned_candidates,
            &mut hit_limit,
            &mut skill_set,
        );
    }
    if hit_limit {
        skill_set.warnings.push(format!(
            "skills_discovery_truncated:max_skills={}",
            cfg.skills.max_skills
        ));
    }
    skill_set
}

/// Only worktree-local project cards and explicitly readable shared cards enter a Worker.
/// Never use the controller overlay or the parent project's paths as project inputs.
pub(crate) fn discover_worker(
    cwd: &Path,
    resource_dir: &str,
    shared: &SkillSet,
    cfg: &crate::infra::config::SkillsConfig,
    gate: &dyn crate::core::permission::PermissionGate,
) -> SkillSet {
    use crate::core::{permission::PermissionDecision, tools::primitive::PrimitiveOperation};
    let mut set = SkillSet::default();
    if !cfg.enabled {
        return set;
    }
    let allowed = |file: &Path| {
        matches!(
            gate.check(PrimitiveOperation::Read, &file.to_string_lossy()),
            Ok(PermissionDecision::Allow { .. })
        )
    };
    let root = cwd.join(resource_dir).join("skills");
    let local = |path: &Path| {
        crate::infra::platform::canonicalize(path).ok().as_deref() == Some(path)
            && path.starts_with(cwd)
            && allowed(path)
    };
    if local(&root) {
        let disabled = cfg.disabled.iter().map(|s| s.trim().to_owned()).collect();
        let mut candidates = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect::<Vec<_>>();
        candidates.sort();
        for base in candidates
            .into_iter()
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with('.'))
            })
            .filter(|p| local(&p.join("SKILL.md")))
            .take(cfg.max_skills)
        {
            inspect_skill_file(
                &base.join("SKILL.md"),
                &base,
                SkillSource::Project,
                &disabled,
                &mut set,
            );
        }
    }
    for skill in shared
        .by_name
        .values()
        .filter(|s| matches!(s.source, SkillSource::Agent | SkillSource::Managed))
    {
        if set.by_name.len() >= cfg.max_skills {
            break;
        }
        if allowed(&skill.file_path) {
            set.by_name
                .entry(skill.name.clone())
                .or_insert_with(|| skill.clone());
        }
    }
    set
}

pub fn spawn_discovery_task(
    cfg: AppConfig,
    agent_workspace_dir: PathBuf,
) -> tokio::task::JoinHandle<SkillSet> {
    tokio::spawn(async move { discover(&cfg, &agent_workspace_dir) })
}

fn scan_root(
    root: &Path,
    source: SkillSource,
    disabled: &HashSet<String>,
    max_skills: usize,
    scanned_candidates: &mut usize,
    hit_limit: &mut bool,
    skill_set: &mut SkillSet,
) {
    if !root.exists() {
        return;
    }

    let Ok(entries) = std::fs::read_dir(root) else {
        skill_set
            .warnings
            .push(format!("skills_root_unreadable:{}", root.display()));
        skill_set.diagnostics.push(SkillDiagnostic {
            path: root.to_path_buf(),
            reason: crate::infra::i18n::tr("skill.rootUnreadable", &[]),
        });
        return;
    };

    let mut entries = entries.flatten().collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.path());

    for entry in entries {
        // Package transactions keep unpublished staging/backup siblings here.
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if *hit_limit {
            return;
        }
        let Ok(file_type) = entry.file_type() else {
            skill_set.diagnostics.push(SkillDiagnostic {
                path: entry.path(),
                reason: crate::infra::i18n::tr("resource.entryType", &[]),
            });
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }

        let path = entry.path();
        let candidate = if file_type.is_dir() {
            let skill_file = path.join("SKILL.md");
            skill_file.is_file().then_some((skill_file, path.clone()))
        } else {
            None
        };

        let Some((skill_file, base_dir)) = candidate else {
            continue;
        };
        *scanned_candidates += 1;
        if *scanned_candidates > max_skills {
            *hit_limit = true;
            return;
        }
        inspect_skill_file(&skill_file, &base_dir, source, disabled, skill_set);
    }
}

fn inspect_skill_file(
    skill_file: &Path,
    base_dir: &Path,
    source: SkillSource,
    disabled: &HashSet<String>,
    skill_set: &mut SkillSet,
) {
    let prefix = match read_frontmatter_prefix(skill_file) {
        Ok(prefix) => prefix,
        Err(error) => {
            skill_set
                .warnings
                .push(format!("skills_scan_unreadable:{}", skill_file.display()));
            skill_set.diagnostics.push(SkillDiagnostic {
                path: skill_file.to_path_buf(),
                reason: error,
            });
            return;
        }
    };

    let frontmatter = match parse(&prefix) {
        Ok(frontmatter) => frontmatter,
        Err(error) => {
            skill_set.diagnostics.push(SkillDiagnostic {
                path: skill_file.to_path_buf(),
                reason: error.to_string(),
            });
            return;
        }
    };

    if disabled.contains(&frontmatter.name) {
        return;
    }

    if let Some(existing) = skill_set.by_name.get(&frontmatter.name) {
        skill_set.warnings.push(format!(
            "skill_shadowed:{} by {}",
            frontmatter.name,
            existing.source.as_str()
        ));
        return;
    }

    skill_set.by_name.insert(
        frontmatter.name.clone(),
        Skill {
            name: frontmatter.name,
            description: frontmatter.description,
            file_path: skill_file.to_path_buf(),
            base_dir: base_dir.to_path_buf(),
            source,
            allowed_tools: frontmatter.allowed_tools,
            disable_model_invocation: frontmatter.disable_model_invocation,
        },
    );
}

fn read_frontmatter_prefix(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|e| crate::infra::i18n::tr("skill.open", &[("detail", &e.to_string())]))?;
    let mut buf = Vec::with_capacity(FRONTMATTER_READ_LIMIT_BYTES);
    let mut chunk = [0_u8; 1024];
    while buf.len() < FRONTMATTER_READ_LIMIT_BYTES {
        let remaining = FRONTMATTER_READ_LIMIT_BYTES - buf.len();
        let chunk_len = chunk.len();
        let read = file
            .read(&mut chunk[..remaining.min(chunk_len)])
            .map_err(|e| {
                crate::infra::i18n::tr("skill.readFrontmatter", &[("detail", &e.to_string())])
            })?;
        if read == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..read]);
        if let Some(end) = complete_frontmatter_end(&buf) {
            return String::from_utf8(buf[..end].to_vec()).map_err(|error| {
                crate::infra::i18n::tr("skill.utf8", &[("detail", &error.to_string())])
            });
        }
    }
    if !buf.starts_with(b"---\n") && !buf.starts_with(b"---\r\n") {
        return Err(crate::infra::i18n::tr("skill.delimiter", &[]));
    }
    Err(crate::infra::i18n::tr(
        "skill.frontmatterLimit",
        &[("limit", &FRONTMATTER_READ_LIMIT_BYTES.to_string())],
    ))
}

/// Returns the exclusive byte offset of a complete YAML closing delimiter. This
/// deliberately works on bytes: a read may end halfway through a UTF-8 body
/// character, but a complete ASCII delimiter before it is still safe to parse.
fn complete_frontmatter_end(bytes: &[u8]) -> Option<usize> {
    let opening_len = if bytes.starts_with(b"---\n") {
        4
    } else if bytes.starts_with(b"---\r\n") {
        5
    } else {
        return None;
    };
    let mut line_start = opening_len;
    while line_start < bytes.len() {
        let line_end = bytes[line_start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|offset| line_start + offset)
            .unwrap_or(bytes.len());
        let content_end = if line_end > line_start && bytes[line_end - 1] == b'\r' {
            line_end - 1
        } else {
            line_end
        };
        if &bytes[line_start..content_end] == b"---" {
            return Some(if line_end < bytes.len() {
                line_end + 1
            } else {
                line_end
            });
        }
        if line_end == bytes.len() {
            break;
        }
        line_start = line_end + 1;
    }
    None
}
