//! `/usage` is a read-only view of already settled main-model calls.
use crate::core::llm::UsageSnapshot;
use crate::infra::i18n::tr;

pub(super) fn render(usage: Option<UsageSnapshot>) -> String {
    let Some(usage) = usage else {
        return tr("slash.usage.empty", &[]);
    };
    let turn = usage.last_turn;
    let counts = |input: u64, output: u64| {
        tr(
            "slash.usage.counts",
            &[
                ("input", &input.to_string()),
                ("output", &output.to_string()),
                ("total", &input.saturating_add(output).to_string()),
            ],
        )
    };
    let mut lines = vec![tr("slash.usage.title", &[])];
    let mut last = turn
        .map(|t| counts(t.input, t.output))
        .unwrap_or_else(|| "—".into());
    if turn.is_some_and(|t| !t.complete) {
        last.push_str(&tr("slash.usage.partial", &[]));
    }
    lines.push(tr("slash.usage.last", &[("value", &last)]));
    let session = counts(usage.session.input_tokens, usage.session.output_tokens);
    lines.push(tr("slash.usage.session", &[("value", &session)]));
    if let Some(t) = turn.filter(|t| t.cache_read.is_some() || t.cache_write.is_some()) {
        let number = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_else(|| "—".into());
        lines.push(tr(
            "slash.usage.cache",
            &[
                ("read", &number(t.cache_read)),
                ("write", &number(t.cache_write)),
            ],
        ));
    }
    lines.join("\n")
}
