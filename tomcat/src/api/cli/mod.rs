//! CLI 子命令：init、doctor、config、session、plugin、audit；无参默认按配置进入 claw/code。

mod audit_cmd;
mod chat_cmd;
mod claw_cmd;
mod code_cmd;
mod config_cmd;
mod init;
pub(crate) mod init_model_wizard;
mod localization;
mod model_cmd;
mod models_toml;
mod multica_cmd;
mod package_cmd;
mod pathrules_cmd;
mod plugin_cmd;
mod self_install_cmd;
mod serve_models_cmd;
mod session_cmd;
mod skill_cmd;
pub(crate) mod splash;
mod workspace_cmd;

#[cfg(test)]
mod tests;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

use crate::{
    ensure_embedded_assets, ensure_work_dir_structure, get_work_dir, init_logging, normalize_path,
    resolve_log_dir, validate_config, AppConfig, AppError, CLI_NAME, DEFAULT_CONFIG_PATH,
};

pub(crate) use audit_cmd::run_audit;
pub use chat_cmd::build_runtime_and_context;
pub use chat_cmd::build_runtime_and_context_with_overrides;
pub(crate) use claw_cmd::run_claw;
pub(crate) use code_cmd::run_code;
pub(crate) use config_cmd::{config_file_path, run_config};
pub(crate) use init::{run_doctor, run_init};
pub(crate) use model_cmd::run_model;
pub(crate) use package_cmd::{run_install, run_packages, run_uninstall};
pub(crate) use pathrules_cmd::run_pathrules;
pub(crate) use plugin_cmd::run_plugin;
pub(crate) use session_cmd::run_session;
pub(crate) use skill_cmd::run_skill;
pub(crate) use workspace_cmd::run_workspace;

#[cfg(test)]
pub(crate) use audit_cmd::{parse_audit_line, read_audit_entries};
#[cfg(test)]
pub(crate) use config_cmd::{resolve_toml_key, set_toml_key};
#[cfg(test)]
pub(crate) use init::{install_tomcat_command, manual_path_lines};
#[cfg(test)]
pub(crate) use init_model_wizard::{apply_model_choice, write_env_entries};
#[cfg(test)]
pub(crate) use plugin_cmd::{
    load_plugin_registry, save_plugin_registry, PluginRegistryEntry, PluginRegistryFile,
};

#[derive(Subcommand, Debug)]
pub enum MulticaSub {
    /// 只读检查本机设置；macOS 还会检查运行中 Multica 的启动环境
    Status,
    /// 撤销 Tomcat 管理的 Multica 设置，恢复默认查找
    Disable,
}

#[derive(Subcommand, Debug)]
pub enum CompatSub {
    /// 使用 Multica 的 Kiro 协议接入 Tomcat
    #[command(subcommand, version)]
    Kiro(KiroSub),
}

#[derive(Subcommand, Debug)]
pub enum KiroSub {
    /// 以 Kiro 兼容模式通过标准输入/输出连接 Tomcat 共享服务
    Acp {
        /// 接受宿主固定参数，不改变 Tomcat 的工具授权
        #[arg(long)]
        trust_all_tools: bool,
        /// 本连接的绝对技能目录，默认使用任务目录下已存在的 .kiro/skills
        #[arg(long)]
        skills_dir: Option<PathBuf>,
        #[command(flatten)]
        options: crate::api::acp::AcpLaunchOptions,
    },
}

/// tomcat CLI：AI Agent 运行时，支持插件管理、会话、配置、审计与对话模式
#[derive(Parser, Debug)]
#[command(
    name = CLI_NAME,
    about = "Tomcat Agent CLI — 轻量级 AI Agent 运行时",
    long_about = "Tomcat 是基于 Rust 的轻量级 AI Agent 运行时。\n支持对话与计划、会话管理和多模型切换。\n提供工具扩展、权限控制与审计，支持浏览器辅助的前端验收。\ntomcat serve 提供多客户端共享服务，ACP 客户端可接入；详见 tomcat acp --help。",
    version
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// 初始化配置，引导 LLM 与安全策略，生成配置文件
    Init,
    /// 安装或更新当前程序；可选配置用户 PATH，不改模型配置或运行中的服务
    SelfInstall {
        /// 同时将用户命令目录加入 PATH
        #[arg(long)]
        add_to_path: bool,
    },
    /// 让 Multica 内置 Kiro 使用 Tomcat（macOS 创建 ~/.local/bin/kiro-cli，Windows 设置用户变量；可能影响多个工作区）
    Multica {
        #[command(subcommand)]
        sub: Option<MulticaSub>,
    },
    /// 检测运行环境、QuickJS 资源与配置合法性，输出修复建议
    Doctor,
    /// 配置管理：get/set/edit
    Config {
        #[command(subcommand)]
        sub: ConfigSub,
    },
    /// 会话管理：list/new/switch/delete/archive/search
    Session {
        #[command(subcommand)]
        sub: SessionSub,
    },
    /// 插件管理：list/load/build/unload/enable/disable/info
    Plugin {
        #[command(subcommand)]
        sub: PluginSub,
    },
    /// 审计日志：list/show/export
    Audit {
        #[command(subcommand)]
        sub: AuditSub,
    },
    /// Skill 管理：list/reload
    Skill {
        #[command(subcommand)]
        sub: SkillSub,
    },
    /// 模型管理：列出 / 新增 / 删除 / Key / 默认模型
    Model {
        #[command(subcommand)]
        sub: ModelSub,
    },
    /// 安装 package / bare plugin / bare skill
    Install {
        /// 本地 source 路径
        source: String,
        /// 安装可见层
        #[arg(long, value_enum)]
        visibility: Option<PackageVisibilityArg>,
        /// scope 安装时显式指定 project 根目录
        #[arg(long)]
        scope_root: Option<String>,
        /// 允许覆盖当前层已有同名资源
        #[arg(long, default_value_t = false)]
        force: bool,
    },
    /// 卸载某层 package 账本记录及其资源目录
    Uninstall {
        /// package 名称
        package: String,
        /// 要卸载的目标层
        #[arg(long, value_enum)]
        visibility: Option<PackageVisibilityArg>,
        /// scope 卸载时显式指定 project 根目录
        #[arg(long)]
        scope_root: Option<String>,
    },
    /// 列出各层已安装 packages
    Packages {
        /// 只查看某一层；缺省时展示当前 scope + agent + global
        #[arg(long, value_enum)]
        visibility: Option<PackageVisibilityArg>,
        /// scope 视图显式指定 project 根目录
        #[arg(long)]
        scope_root: Option<String>,
    },
    /// 工作区管理：add/list/remove
    Workspace {
        #[command(subcommand)]
        sub: WorkspaceSub,
    },
    /// 路径规则管理：add/list（plan §9 / PR-10）
    Pathrules {
        #[command(subcommand)]
        sub: PathRulesSub,
    },
    /// 进入全局会话模式（不绑定 cwd）
    Claw {
        /// 恢复上次会话（默认行为，显式语义）
        #[arg(long, default_value_t = false)]
        resume: bool,
    },
    /// 进入按项目隔离的对话模式
    Code {
        /// 恢复上次会话（默认行为，显式语义）
        #[arg(long, default_value_t = false)]
        resume: bool,
    },
    /// 通过 Agent Client Protocol（ACP）及标准输入/输出接入本机共享服务
    #[command(
        long_about = "通过 Agent Client Protocol（ACP）及标准输入/输出接入本机共享服务。通常由 ACP 客户端启动；标准输入/输出用于协议通信，而非交互式终端对话。实际连接会复用或按需启动共享服务；查看帮助不会建立连接。\n以下设置用于本连接控制的会话。--mode 设置初始会话模式；--plan-review、--question-policy、--plan-start 分别控制保存后的评审、普通问题回答和明确开工时的额外询问。\n自动交互策略不会绕过工具权限。保存或评审计划不等于批准实施；--plan-start=auto 也不会让保存或评审自动触发开发。"
    )]
    Acp {
        /// 本连接控制会话使用的私有技能目录；须为绝对、可读取目录。省略时不追加连接私有目录，不因此授予工具访问权限
        #[arg(long)]
        skills_dir: Option<std::path::PathBuf>,
        #[command(flatten)]
        options: crate::api::acp::AcpLaunchOptions,
    },
    /// 显式选择宿主兼容模式
    #[command(subcommand)]
    Compat(CompatSub),
    /// 共享服务管理；--stdio 保留独立进程协议
    #[command(args_conflicts_with_subcommands = true)]
    Serve {
        #[command(subcommand)]
        sub: Option<ServeSub>,
        /// 显式选择 stdio 传输（Phase 1 主路径）
        #[arg(long, default_value_t = false, conflicts_with = "ws")]
        stdio: bool,
        /// 预留给 Phase 2 的 WebSocket 传输
        #[arg(long, default_value_t = false, conflicts_with = "stdio")]
        ws: bool,
        /// 导出 serve 协议 schema 工件并退出
        #[arg(long = "print-schema", default_value_t = false)]
        print_schema: bool,
    },
    /// 兼容旧命令；等价于 `tomcat code`
    #[command(hide = true)]
    Chat {
        /// 恢复上次会话（默认行为，显式语义）
        #[arg(long, default_value_t = false)]
        resume: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ServeSub {
    /// 启动或复用本机共享服务
    Start {
        /// 在当前终端前台运行
        #[arg(long)]
        foreground: bool,
    },
    /// 查看服务身份与运行状态（JSON）
    Status,
    /// 按共享服务的已保存配置列出模型目录（JSON；不启动或连接服务）
    Models,
    /// 停止共享服务及全部任务
    Stop,
    /// 停止全部任务并用当前版本重启服务
    Restart,
    /// 内部服务进程入口
    #[command(hide = true)]
    Run {
        /// 已解析的绝对数据目录
        #[arg(long)]
        work_dir: PathBuf,
        /// Service identity selected by the connecting client, not ambient config
        #[arg(long)]
        agent_id: String,
    },
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionScopeArg {
    Code,
    Claw,
}

impl SessionScopeArg {
    pub fn into_mode(self) -> crate::SessionMode {
        match self {
            Self::Code => crate::SessionMode::Code,
            Self::Claw => crate::SessionMode::Claw,
        }
    }
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageVisibilityArg {
    Scope,
    Agent,
    Global,
}

impl PackageVisibilityArg {
    pub fn into_visibility(self) -> crate::core::package::PackageVisibility {
        match self {
            Self::Scope => crate::core::package::PackageVisibility::Scope,
            Self::Agent => crate::core::package::PackageVisibility::Agent,
            Self::Global => crate::core::package::PackageVisibility::Global,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum ConfigSub {
    /// 获取配置项（无 key 时输出完整配置）
    Get {
        /// 配置项路径，如 log.level、llm.default_model
        key: Option<String>,
    },
    /// 设置配置项（自动校验合法性）
    Set {
        /// 配置项路径，如 log.level、security.audit_log_retention_days
        key: String,
        /// 新值（自动推断类型：整数/布尔/字符串）
        value: String,
    },
    /// 用编辑器打开配置文件（读取 $EDITOR，默认 vi/notepad）
    Edit,
}

#[derive(Subcommand, Debug)]
pub enum SessionSub {
    /// 列出所有会话
    List {
        #[arg(long, value_enum)]
        scope: Option<SessionScopeArg>,
    },
    /// 创建新会话
    New {
        #[arg(long, value_enum)]
        scope: Option<SessionScopeArg>,
    },
    /// 切换到指定 session_id
    Switch {
        session_id: String,
        #[arg(long, value_enum)]
        scope: Option<SessionScopeArg>,
    },
    /// 删除会话
    Delete {
        session_id: String,
        #[arg(long, value_enum)]
        scope: Option<SessionScopeArg>,
    },
    /// 归档会话
    Archive {
        session_id: String,
        #[arg(long, value_enum)]
        scope: Option<SessionScopeArg>,
    },
    /// 搜索会话（MVP 占位：仅列出）
    Search {
        query: Option<String>,
        #[arg(long, value_enum)]
        scope: Option<SessionScopeArg>,
    },
}

#[derive(Subcommand, Debug)]
pub enum WorkspaceSub {
    /// 添加工作区目录
    Add {
        /// 要添加的目录路径（与 --cwd 二选一）
        path: Option<String>,
        /// 将当前工作目录加入授权列表
        #[arg(long)]
        cwd: bool,
    },
    /// 列出已授权的工作区
    List,
    /// 移除工作区目录
    Remove {
        /// 要移除的目录路径
        path: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum PathRulesSub {
    /// 追加一条 path_rule（与 `tomcat config set primitive.path_rules <json>` 等价）
    Add {
        /// 目标路径（支持 `~` 前缀；不存在仅警告，仍允许写入）
        path: String,
        /// 规则模式：deny（拒绝读写）/ readonly（仅可读）
        #[arg(long, default_value = "readonly")]
        mode: String,
    },
    /// 列出当前生效的全部 path_rules（builtin / user / session 三段）
    List,
}

#[derive(Subcommand, Debug)]
pub enum PluginSub {
    /// 列出已加载插件
    List,
    /// 从磁盘路径加载插件
    Load {
        /// 插件根目录路径或清单文件（plugin.json）路径
        path: String,
    },
    /// 从 src/ 构建插件交付产物
    Build {
        /// 插件根目录路径或清单文件（plugin.json）路径
        path: String,
    },
    /// 卸载已加载的插件
    Unload {
        /// 插件 ID
        id: String,
    },
    /// 启用已加载的插件
    Enable {
        /// 插件 ID
        id: String,
    },
    /// 禁用已加载的插件
    Disable {
        /// 插件 ID
        id: String,
    },
    /// 查看插件详细信息
    Info {
        /// 插件 ID
        id: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum AuditSub {
    /// 列出最近的审计记录
    List {
        /// 最多显示条数（默认 50）
        #[arg(short, long)]
        limit: Option<u32>,
    },
    /// 查看单条审计记录详情
    Show {
        /// 审计记录序号
        id: String,
    },
    /// 导出审计记录为 JSON 文件
    Export {
        /// 导出目标文件路径（JSON 格式）
        path: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
pub enum SkillSub {
    /// 列出当前发现到的 skill 与诊断
    List,
    /// 重扫技能目录并打印新的发现结果
    Reload,
}

#[derive(Subcommand, Debug)]
pub enum ModelSub {
    /// 列出当前可见模型与 Key 状态
    List,
    /// 新增或覆盖一个用户模型
    Add {
        /// 模型 id（如 my-gateway）
        id: String,
        /// 上游协议族：openai / openai-responses / anthropic-messages / google-gemini
        #[arg(long)]
        api: String,
        /// provider 名（决定默认 API Key 环境变量名）
        #[arg(long)]
        provider: String,
        /// 实际请求发给上游的 model 名；缺省时等于 id
        #[arg(long)]
        model_name: Option<String>,
        /// API Key 环境变量名（默认按 provider 推断）
        #[arg(long)]
        api_key_env: Option<String>,
        /// 上游 base_url
        #[arg(long)]
        base_url: Option<String>,
        /// 是否支持 vision
        #[arg(long, default_value_t = false)]
        vision: bool,
        /// 是否支持 files
        #[arg(long, default_value_t = false)]
        files: bool,
        /// 是否支持 tools
        #[arg(long, default_value_t = true)]
        tools: bool,
        /// 是否支持 reasoning
        #[arg(long, default_value_t = false)]
        reasoning: bool,
        /// context window
        #[arg(long)]
        context_window: Option<u32>,
        /// 可选 context window 档位（可重复传入）；传入后必须包含 --context-window
        #[arg(long = "context-window-option")]
        context_window_options: Vec<u32>,
        /// maximum output tokens for one request
        #[arg(long)]
        max_output_tokens: Option<u32>,
        /// 模型描述
        #[arg(long)]
        description: Option<String>,
        /// thinking format（如 deepseek / doubao / anthropic）
        #[arg(long)]
        thinking_format: Option<String>,
    },
    /// 删除一个用户模型；内置模型不可删
    Remove { id: String },
    /// 管理 provider API Key
    Key {
        #[command(subcommand)]
        sub: ModelKeySub,
    },
    /// 设置 llm.default_model
    Default { model: String },
}

#[derive(Subcommand, Debug)]
pub enum ModelKeySub {
    /// 写入 provider / ENV_NAME 对应的 API Key
    Set {
        provider: String,
        value: Option<String>,
    },
    /// 列出当前模型所需的 API Key 槽位
    List,
}

const TOMCAT_AGENT_ACTIVE_ENV: &str = "TOMCAT_AGENT_ACTIVE";

fn nested_agent_invocation_active() -> bool {
    matches!(std::env::var(TOMCAT_AGENT_ACTIVE_ENV).as_deref(), Ok("1"))
}

fn nested_invocation_mutates_state(cmd: &Commands) -> bool {
    match cmd {
        Commands::Init | Commands::SelfInstall { .. } => true,
        Commands::Multica { sub } => !matches!(sub, Some(MulticaSub::Status)),
        Commands::Doctor => false,
        Commands::Config { sub } => !matches!(sub, ConfigSub::Get { .. }),
        Commands::Session { sub } => matches!(
            sub,
            SessionSub::New { .. }
                | SessionSub::Switch { .. }
                | SessionSub::Delete { .. }
                | SessionSub::Archive { .. }
        ),
        Commands::Plugin { sub } => matches!(
            sub,
            PluginSub::Load { .. }
                | PluginSub::Unload { .. }
                | PluginSub::Enable { .. }
                | PluginSub::Disable { .. }
        ),
        Commands::Audit { .. } => false,
        Commands::Skill { .. } => false,
        Commands::Model { sub } => !matches!(
            sub,
            ModelSub::List
                | ModelSub::Key {
                    sub: ModelKeySub::List
                }
        ),
        Commands::Install { .. } | Commands::Uninstall { .. } => true,
        Commands::Packages { .. } => false,
        Commands::Workspace { sub } => {
            matches!(sub, WorkspaceSub::Add { .. } | WorkspaceSub::Remove { .. })
        }
        Commands::Pathrules { sub } => matches!(sub, PathRulesSub::Add { .. }),
        // Schema export exits immediately and never starts a session or server.
        Commands::Serve {
            print_schema, sub, ..
        } => match sub {
            Some(ServeSub::Status | ServeSub::Models) => false,
            Some(_) => true,
            None => !print_schema,
        },
        Commands::Acp { .. }
        | Commands::Compat(_)
        | Commands::Claw { .. }
        | Commands::Code { .. }
        | Commands::Chat { .. } => true,
    }
}

fn guard_nested_invocation(cmd: Option<&Commands>) -> Result<(), AppError> {
    guard_nested_invocation_for(nested_agent_invocation_active(), cmd)
}

// Keep policy independent of process-global environment so tests can supply
// both inputs without changing the active agent's safety flag.
fn guard_nested_invocation_for(active: bool, cmd: Option<&Commands>) -> Result<(), AppError> {
    if !active {
        return Ok(());
    }
    let Some(cmd) = cmd else {
        return Ok(());
    };
    if nested_invocation_mutates_state(cmd) {
        return Err(AppError::Config(crate::infra::i18n::tr(
            "cli.nestedGuard",
            &[],
        )));
    }
    Ok(())
}

/// 解析参数并执行对应子命令；无子命令时按配置进入默认 session mode。
pub fn run_cli() -> Result<(), AppError> {
    crate::infra::platform::prepare_console();
    let cli = localization::parse();
    let had_explicit_command = cli.command.is_some();

    guard_nested_invocation(cli.command.as_ref())?;
    // Capture the host's environment before loading Tomcat's own dotenv/credentials.
    let client_environment = matches!(
        cli.command.as_ref(),
        Some(Commands::Acp { .. } | Commands::Compat(_))
    )
    .then(crate::infra::platform::EnvironmentSnapshot::capture)
    .transpose()?;

    match cli.command.as_ref() {
        Some(Commands::Init) => return run_init(),
        Some(Commands::SelfInstall { add_to_path }) => {
            return self_install_cmd::run_self_install(*add_to_path);
        }
        Some(Commands::Multica { sub }) => return multica_cmd::run(sub.as_ref()),
        Some(Commands::Doctor) => return run_doctor(),
        _ => {}
    }

    let config_path = normalize_path(DEFAULT_CONFIG_PATH).ok();
    let (cfg, ignored_keys) = match cli.command.as_ref() {
        Some(Commands::Serve {
            sub: Some(ServeSub::Models),
            ..
        }) => {
            // This read-only path owns both config loads and their safe errors; no bootstrap.
            return serve_models_cmd::run(config_path.as_deref());
        }
        Some(Commands::Serve {
            sub: Some(ServeSub::Run { work_dir, agent_id }),
            ..
        }) => crate::api::serve::service::load_saved_configuration(
            config_path.as_deref(),
            work_dir,
            agent_id,
        )?,
        _ => crate::infra::config::load_config_with_ignored_keys(config_path.as_deref())?,
    };
    if let Err(e) = validate_config(&cfg) {
        eprintln!(
            "{}",
            crate::infra::i18n::tr("cli.config.invalid", &[("detail", &e.to_string())])
        );
        return Ok(());
    }
    ensure_work_dir_structure(&cfg)?;
    ensure_embedded_assets(&cfg)?;
    // Materialize before any connector registry can cache an empty configuration.
    // Log a failure only after the logging subscriber is installed below.
    let default_mcp = crate::core::connector::mcp::builtin::materialize_default_mcp_json(&cfg);
    let builtin_plugins = crate::ext::plugin::builtin::materialize_builtin_plugins(&cfg);

    preload_runtime_env(&cfg)?;

    let log_dir = resolve_log_dir(&cfg)?;
    std::fs::create_dir_all(&log_dir).map_err(AppError::Io)?;
    init_logging(
        &cfg.log,
        if cfg.log.file_enabled {
            Some(log_dir.as_path())
        } else {
            None
        },
    )?;

    if let Err(error) = default_mcp {
        tracing::warn!(%error, "could not create default MCP configuration; continuing startup");
    }

    if let Err(error) = builtin_plugins {
        tracing::warn!(%error, "could not materialize built-in plugins; continuing startup");
    }

    crate::infra::config::warn_ignored_config_keys(&ignored_keys);

    let cmd = match cli.command {
        Some(cmd) => cmd,
        None => match resolve_default_cli_session_mode(&cfg)? {
            crate::SessionMode::Code => Commands::Code { resume: false },
            crate::SessionMode::Claw => Commands::Claw { resume: false },
        },
    };

    if !had_explicit_command {
        guard_nested_invocation(Some(&cmd))?;
    }

    let run_acp = |skills_dir, options: crate::api::acp::AcpLaunchOptions| {
        crate::api::acp::run(
            &cfg,
            client_environment.expect("ACP environment captured before bootstrap"),
            skills_dir,
            options.provided(),
        )
    };
    match cmd {
        Commands::Init => unreachable!("init handled before config load"),
        Commands::SelfInstall { .. } => unreachable!("self-install handled before config load"),
        Commands::Multica { .. } => unreachable!("multica handled before config load"),
        Commands::Doctor => unreachable!("doctor handled before config load"),
        Commands::Config { sub } => run_config(sub, &cfg),
        Commands::Session { sub } => run_session(sub, &cfg),
        Commands::Install {
            source,
            visibility,
            scope_root,
            force,
        } => run_install(source, visibility, scope_root, force, &cfg),
        Commands::Uninstall {
            package,
            visibility,
            scope_root,
        } => run_uninstall(package, visibility, scope_root, &cfg),
        Commands::Packages {
            visibility,
            scope_root,
        } => run_packages(visibility, scope_root, &cfg),
        Commands::Workspace { sub } => run_workspace(sub, &cfg),
        Commands::Pathrules { sub } => run_pathrules(sub, &cfg),
        Commands::Plugin { sub } => run_plugin(sub, &cfg),
        Commands::Audit { sub } => run_audit(sub, &cfg),
        Commands::Skill { sub } => run_skill(sub, &cfg),
        Commands::Model { sub } => run_model(sub, &cfg),
        Commands::Claw { resume } => run_claw(resume, &cfg),
        Commands::Code { resume } => run_code(resume, &cfg),
        Commands::Acp {
            skills_dir,
            options,
        } => run_acp(skills_dir, options),
        Commands::Compat(CompatSub::Kiro(KiroSub::Acp {
            skills_dir,
            options,
            ..
        })) => {
            let root = match skills_dir {
                Some(root) => Some(root),
                None => {
                    let cwd = std::env::current_dir()?;
                    let root = cwd.join(".kiro/skills");
                    // A project symlink must not turn implicit discovery into an
                    // explicit grant to read a host directory outside the project.
                    if root.try_exists()? {
                        let resolved = crate::infra::platform::canonicalize(root)?;
                        if !resolved.starts_with(crate::infra::platform::canonicalize(cwd)?) {
                            return Err(AppError::Config(
                                "implicit skills path outside task directory".into(),
                            ));
                        }
                        Some(resolved)
                    } else {
                        None
                    }
                }
            };
            run_acp(root, options.for_kiro())
        }
        Commands::Serve {
            sub: Some(action), ..
        } => crate::api::serve::service::run(action, &cfg),
        Commands::Serve {
            sub: None,
            stdio,
            ws,
            print_schema,
        } => crate::api::serve::run_serve(
            crate::api::serve::ServeCliArgs {
                stdio,
                ws,
                print_schema,
            },
            &cfg,
        ),
        Commands::Chat { resume } => run_code(resume, &cfg),
    }
}

pub(crate) fn preload_runtime_env(cfg: &AppConfig) -> Result<(), AppError> {
    let Ok(work_dir) = get_work_dir(cfg) else {
        return Ok(());
    };
    let env_path = work_dir.join("assets").join(".env");
    if !env_path.exists() {
        return Ok(());
    }

    if crate::infra::config::saved_configuration_only() {
        return crate::core::llm::auth::refresh_managed_credentials(&env_path);
    }

    let preloaded = crate::infra::config::read_env_entries(&env_path)?
        .into_keys()
        .filter(|name| std::env::var_os(name).is_none())
        .collect::<Vec<_>>();
    // 在 init_logging 之前加载 .env，使 RUST_LOG 等变量参与 EnvFilter（dotenvy 默认不覆盖已存在的环境变量）。
    dotenvy::from_path(&env_path)
        .map_err(|error| crate::infra::config::env_file_error(&env_path, error))?;
    crate::core::llm::auth::record_preloaded_env_names(preloaded);
    crate::core::llm::auth::refresh_managed_credentials(&env_path)?;
    Ok(())
}

pub(crate) fn resolve_default_cli_session_mode(
    cfg: &AppConfig,
) -> Result<crate::SessionMode, AppError> {
    let env_override = std::env::var("TOMCAT_SESSION_MODE").ok();
    crate::resolve_session_mode(&cfg.session.default_mode, env_override.as_deref())
}
