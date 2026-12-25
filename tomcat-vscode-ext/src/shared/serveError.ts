import { t } from "./i18n";

/** Translate known service errors at the UI boundary, keeping the wire code intact. */
export function knownServeError(code: string | null | undefined): string | undefined {
  return code === "session_cwd_missing" ? t("session.cwdMissing") : undefined;
}
