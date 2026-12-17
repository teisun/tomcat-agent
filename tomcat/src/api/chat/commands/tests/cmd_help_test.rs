//! Tests for `commands::cmd_help`.

use super::super::{parse_chat_command, ChatCommand};
use crate::api::chat::commands::help_text;
use crate::infra::i18n::{tr_in, Locale};

#[test]
fn help_text_renders_each_shared_command_once() {
    let help = help_text();
    for command in super::super::shared_slash_commands() {
        assert!(help.contains(&command.usage));
        assert!(help.contains(&command.summary));
    }
    assert_eq!(help.matches("/install").count(), 1);
    assert_eq!(help.matches("/usage").count(), 1);
}

#[test]
fn help_text_mentions_project_command_invocation() {
    let text = help_text();
    assert!(text.contains(&tr_in(Locale::En, "slash.help", &[])));
    for command in ["/command list", "/command use"] {
        assert!(text.contains(command), "missing {command}: {text}");
    }
}

fn assert_not_command(input: &str) {
    assert!(matches!(
        parse_chat_command(input),
        ChatCommand::NotACommand(_)
    ));
}

#[test]
fn help_command_is_lowercase_only() {
    assert_eq!(parse_chat_command("/help"), ChatCommand::Help);
    assert!(matches!(
        parse_chat_command("/help foo"),
        ChatCommand::UsageError { .. }
    ));
    assert_not_command("/HELP");
}

#[test]
fn help_text_mentions_checkpoint_commands() {
    let h = help_text();
    assert!(
        h.contains(&tr_in(Locale::En, "slash.install.usage", &[])),
        "/help 应列出 /install：{}",
        h
    );
    assert!(h.contains("/skill list"), "/help 应列出 /skill list：{}", h);
    assert!(
        h.contains("/skill reload"),
        "/help 应列出 /skill reload：{}",
        h
    );
    assert!(
        h.contains("/skill use <name>"),
        "/help 应列出 /skill use：{}",
        h
    );
    assert!(h.contains("/ckpt"), "/help 应列出 /ckpt：{}", h);
    assert!(h.contains("/restore"), "/help 应列出 /restore：{}", h);
}

#[test]
fn help_text_mentions_plan_without_goal_argument() {
    let h = help_text();
    assert!(
        h.contains("\n  /plan                      "),
        "/help 应列出无参 /plan：{}",
        h
    );
    assert!(
        !h.contains("/plan \""),
        "/help 不应再暴露旧的 /plan 目标参数用法：{}",
        h
    );
    assert!(
        h.contains("/plan build <plan_id/path>"),
        "/help 应恢复 /plan build 的 path 语义：{}",
        h
    );
}
