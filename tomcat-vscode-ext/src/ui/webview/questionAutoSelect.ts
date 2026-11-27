import { CLOCK, DELAY_MS, type ErrorRecoveryClock } from "./errorRecovery";
import type { AskQuestionResult, AskQuestionWireRequest } from "../../serveClient/protocol";

/** One host-side deadline for this live control request, independent of webview mounts. */
export function scheduleQuestionAnswer(request: AskQuestionWireRequest, due: (result: AskQuestionResult) => void, clock: ErrorRecoveryClock = CLOCK) {
  if (request.autoSelect !== true || !request.questions.length) return;
  const answers = [];
  for (const question of request.questions) {
    const choices = question.options.filter(o => o.recommended);
    if (choices.length !== 1) return;
    answers.push({questionId: question.id, optionIds: [choices[0].id], pickedRecommended: true});
  }
  const result: AskQuestionResult = {answers, autoSelected: true, cancelled: false, outcome: "answered"};
  let active = true;
  const dueAt = clock.now() + DELAY_MS;
  const timer = clock.setTimeout(() => { if (active) { active = false; due(result); } }, DELAY_MS);
  timer.unref?.();
  return {dueAt, cancel() { active = false; clock.clearTimeout(timer); }};
}
