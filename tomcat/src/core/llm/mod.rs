//! # LLM 统一接入模块
//!
//! 定义 [`LlmProvider`] trait 与协议无关的请求/响应/流事件类型。**Provider 实现文件**
//! （`openai.rs` / `openai_responses.rs` / 未来新增的 `xxx.rs`）由 [`registry`] 子模块
//! 通过 `#[cfg] #[path]` 内挂并提供 [`build_provider`]，本入口**不再**为每个 Provider 显式
//! `mod xxx;` 与 `pub use xxx::XxxProvider;`——上层一律通过 registry / resolver 产出的
//! `Arc<dyn LlmProvider>` 使用具体实现。
//!
//! 模型/会话相关的 token 统计在 [`token_usage`]，model_override 由请求层传入并与
//! `SessionEntry` 约定一致。本模块不直接依赖 `SessionEntry`，仅消费已解析的
//! [`ChatRequest`]。

pub mod admin;
pub mod auth;
pub mod catalog;
pub(crate) mod endpoint;
pub mod files_api;
pub(crate) mod http_client;
pub(crate) mod multimodal;
pub mod openai_files;
mod prompt_cache_key;
mod provider;
mod registry;
pub mod remote_models;
pub mod replay_policy;
pub mod resolver;
pub(crate) mod retry_delay;
pub mod speed;
pub(crate) mod stream_collect;
pub mod system_prompt;
pub mod thinking_policy;
mod token_usage;
pub(crate) mod tool_result_media;
mod types;
pub(crate) use types::IMAGE_PROVIDER_RENDITION_MIME;

pub use admin::{
    list_model_views, list_model_views_with_prefs, list_provider_keys, remove_provider,
    remove_user_model, remove_user_model_with_config_path, resolve_provider_key_env_name,
    set_default_model, set_provider_key, set_utility_model, upsert_user_model, upsert_user_models,
    with_current_model_catalog, ModelEntryInput, ModelKeyStatus, ModelSource, ModelView,
    ProviderKeyInput, ProviderKeyView, RemoveProviderResult, UpsertModelsResult,
};
pub use auth::{env_name_for_provider, missing_key_message, AuthStore, Credential, KeySource};
pub use catalog::{Capabilities, ModelCatalog, ModelEntry, SharedModelCatalog};
pub use files_api::{
    build_openai_compatible_files_adapter, AnthropicFilesAdapter, FilesApiAdapter, ImageRefSlot,
    MoonshotFilesAdapter, OpenAiFilesAdapter, ANTHROPIC_FILES_BETA,
};
pub(crate) use multimodal::degrade_unsupported_multimodal;
pub use openai_files::FilesApiProviderContext;
pub use prompt_cache_key::PromptCacheKeyFamily;
pub use provider::LlmProvider;
pub use registry::{build_provider, registered_provider_ids};
#[allow(unused_imports)]
pub use replay_policy::{
    model_family, plan as plan_replay, CaptureMode, ProviderCompatProfile, ReplayAcceptance,
    ReplayAction,
};
pub use resolver::{
    DefaultLlmResolver, EffectiveModelLimits, LimitSource, LlmResolver, LlmScene, ResolvedCall,
};
pub use speed::Speed;
pub use system_prompt::{SystemPromptSnapshot, ToolSurface};
pub use thinking_policy::ThinkingLevel;
pub(crate) use token_usage::RunUsage;
pub use token_usage::{SessionTokenUsage, TurnUsage, UsageSnapshot};
#[allow(unused_imports)]
pub use types::{
    ChatMessage, ChatMessageContent, ChatMessageContentPart, ChatMessageRole, ChatRequest,
    ChatResponse, ChatResponseChoice, ContextRefKind, ContextReference, ContinuityMetadata,
    FileSource, ImageSource, MessageKind, ProviderRefs, ReasoningContinuation, ReasoningFormat,
    ReplayRequirement, StreamEvent, ThinkingSource, TokenUsage, FILE_MAX_BYTES, IMAGE_MAX_BYTES,
};

#[cfg(test)]
mod tests;
