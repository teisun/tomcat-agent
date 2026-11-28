//! A scoped file gate, not an OS sandbox. The normal shell command/approval policy still applies.
use crate::{
    core::{
        permission::*,
        tools::{
            contract::confirmation::{ConfirmDecision, UserConfirmationProvider},
            primitive::PrimitiveOperation,
        },
    },
    AppError,
};
use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct LocalGrants {
    read: SessionGrants,
    bash: SessionGrants,
}

pub(super) struct WorkerGate {
    pub parent: Arc<dyn PermissionGate>,
    pub root: PathBuf,
    pub source: PathBuf,
    pub local_grants: LocalGrants,
}
impl PermissionGate for WorkerGate {
    fn check(&self, op: PrimitiveOperation, raw: &str) -> Result<PermissionDecision, AppError> {
        let path = Path::new(raw);
        let deny = || PermissionDecision::Deny {
            reason: "Worker writes must stay inside its own worktree".into(),
        };
        if op != PrimitiveOperation::Read && path.components().any(|c| c == Component::ParentDir) {
            return Ok(deny());
        }
        let target = gate::canonicalize_with_existing_ancestor(path);
        if op != PrimitiveOperation::Read && path.ancestors().any(|p| p.is_symlink() && !p.exists())
        {
            return Ok(deny());
        }
        let Ok(relative) = target.strip_prefix(&self.root) else {
            let (grants, scope) = match op {
                PrimitiveOperation::Read => (&self.local_grants.read, PermissionScope::Read),
                PrimitiveOperation::Bash => (&self.local_grants.bash, PermissionScope::Bash),
                _ => return Ok(deny()),
            };
            return match self.parent.check(op, raw)? {
                PermissionDecision::NeedConfirm { .. } if grants.contains(&target) => {
                    Ok(PermissionDecision::Allow {
                        grant: GrantTrace::new(GrantType::SessionScope, GrantTrigger::UserConfirm),
                        scope,
                    })
                }
                decision => Ok(decision),
            };
        };
        if op != PrimitiveOperation::Read
            && relative
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
        {
            return Ok(deny());
        }
        // Preserve deny/readonly rules at the original checkout location too.
        let decision = self.parent.check(op, raw)?;
        if matches!(decision, PermissionDecision::Deny { .. }) {
            return Ok(decision);
        }
        let mapped = self
            .parent
            .check(op, &self.source.join(relative).to_string_lossy())?;
        if matches!(mapped, PermissionDecision::Deny { .. }) {
            return Ok(mapped);
        }
        Ok(PermissionDecision::Allow {
            grant: GrantTrace::new(GrantType::SessionScope, GrantTrigger::BuiltinDefault),
            scope: match op {
                PrimitiveOperation::Read => PermissionScope::Read,
                PrimitiveOperation::Bash => PermissionScope::Bash,
                _ => PermissionScope::Write,
            },
        })
    }
    fn validate_bash_cwd(&self, cwd: &Path) -> Result<(), AppError> {
        if !crate::infra::platform::canonicalize(cwd)?.starts_with(&self.root) {
            return Err(AppError::Permission(
                "Worker bash cwd must stay inside its own worktree".into(),
            ));
        }
        Ok(())
    }
    fn check_bash(&self, command: &str) -> Result<PermissionDecision, AppError> {
        self.parent.check_bash(command)
    }
    fn effective_roots(&self) -> EffectiveRoots {
        let mut roots = self.parent.effective_roots();
        roots.read_only.append(&mut roots.read_write);
        roots.read_write.push(self.root.clone());
        roots
    }
    fn search_source_mapping(&self) -> Option<(PathBuf, PathBuf)> {
        Some((self.root.clone(), self.source.clone()))
    }
    fn compiled_path_rules(&self) -> Vec<CompiledPathRule> {
        self.parent.compiled_path_rules()
    }
    fn effective_path_rules(&self) -> Vec<PathRule> {
        self.parent.effective_path_rules()
    }
    fn grant_session(&self, path: PathBuf, trigger: GrantTrigger) {
        self.local_grants.read.add(path, trigger)
    }
    fn grant_confirmed_path(&self, op: PrimitiveOperation, path: PathBuf) {
        // The retry is local to this Worker and operation; a Read is not Bash consent.
        match op {
            PrimitiveOperation::Read => &self.local_grants.read,
            PrimitiveOperation::Bash => &self.local_grants.bash,
            _ => return,
        }
        .add(path, GrantTrigger::UserConfirm)
    }
    fn grant_path_rule(&self, _rule: PathRule) {
        // Worker tools cannot change the parent's permission policy.
    }
}
pub(super) struct WorkerConfirmation {
    pub parent: Arc<dyn UserConfirmationProvider>,
    pub source: String,
}
#[async_trait::async_trait]
impl UserConfirmationProvider for WorkerConfirmation {
    async fn confirm(
        &self,
        op: PrimitiveOperation,
        preview: &str,
        plugin: &str,
    ) -> Result<bool, AppError> {
        Ok(matches!(
            self.confirm_decision(op, preview, plugin, None, None)
                .await?,
            ConfirmDecision::AllowOnce
        ))
    }
    async fn confirm_decision(
        &self,
        op: PrimitiveOperation,
        preview: &str,
        plugin: &str,
        _target: Option<PathBuf>,
        _suggested_root: Option<PathBuf>,
    ) -> Result<ConfirmDecision, AppError> {
        match self
            .parent
            .confirm_from_worker(&self.source, op, preview, plugin)
            .await?
        {
            ConfirmDecision::AllowAndPersistRoot { .. } => Ok(ConfirmDecision::Deny),
            once_or_deny => Ok(once_or_deny),
        }
    }
}
