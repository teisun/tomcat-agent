import { useId, useRef, useState } from "react";
import type { UsageSnapshot } from "../../../src/serveClient/wire";
import { useT } from "../i18n/LocaleProvider";

function number(value: number | null | undefined): string {
  return value == null ? "—" : value.toLocaleString();
}

export function TokenUsage({ usage, label, testId }: {
  usage: UsageSnapshot;
  label: string;
  testId: string;
}) {
  const t = useT();
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const { lastTurn: last, session } = usage;
  const { cache_read_tokens: read, cache_observed_input_tokens: observed } = session;
  const title = t("usage.title");
  return (
    <div className="tc-composer__context tc-usage" onBlur={() => setOpen(false)}
      onKeyDown={event => {
        if (open && event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          setOpen(false);
          button.current?.focus();
        }
      }}>
      <button type="button" ref={button} data-testid={testId} title={title}
        aria-label={label ? `${title} · ${label}` : title} aria-expanded={open} aria-controls={open ? id : undefined}
        onClick={() => setOpen(value => !value)}>{label || t("usage.open")}</button>
      {open && <div id={id} className="tc-usage__panel" role="region" aria-label={title}
        onMouseDown={event => event.preventDefault()}>
        <table>
          <caption>{title}</caption>
          <thead><tr><td /><th scope="col">{t("usage.last")}</th><th scope="col">{t("usage.session")}</th></tr></thead>
          <tbody>
            <tr><th scope="row">{t("usage.input")}</th><td>{number(last?.input)}</td><td>{number(session.input_tokens)}</td></tr>
            <tr><th scope="row">{t("usage.output")}</th><td>{number(last?.output)}</td><td>{number(session.output_tokens)}</td></tr>
            <tr><th scope="row">{t("usage.total")}</th><td>{number(last && last.input + last.output)}</td><td>{number(session.input_tokens + session.output_tokens)}</td></tr>
          </tbody>
        </table>
        {observed != null && observed > 0 && read != null && read <= observed && (
          <div>{t("usage.cache", { rate: `${(100 * read / observed).toFixed(1)}%` })}</div>
        )}
        {last && !last.complete && <div>{t("usage.partial")}</div>}
        <div>{t("usage.updated")}</div>
      </div>}
    </div>
  );
}
