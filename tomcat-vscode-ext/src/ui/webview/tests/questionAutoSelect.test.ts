import { describe, it, expect } from "vitest";
import { recoveryFixture } from "./errorRecoveryFixture";

const request = {requestId: "q", responseEvent: "reply", autoSelect: true, questions: ["A", "B"].map(id => ({id, prompt: id, options: [{id: "first", label: "First"}, {id: "second", label: "Second", recommended: true}]}))};
const expected = request.questions.map(({id}) => ({questionId: id, optionIds: ["second"], pickedRecommended: true}));
describe("host question deadline", () => {
  it("submits every recommendation at 5 minutes, once even if the request is redelivered", async () => {
    const {provider,time} = recoveryFixture();
    try {
      const promises = [provider.askUser(request,"s1"), provider.askUser(request,"s1")];
      expect(provider.currentState().sessionViews.s1.questionDeadlines?.q).toBe(time.clock.now()+300000);
      time.advance(299999); expect(time.pending()).toBe(1);
      time.advance(1);
      for (const reply of await Promise.all(promises)) expect(reply.result).toMatchObject({outcome:"answered", autoSelected:true, answers:expected});
      expect(time.pending()).toBe(0);
    } finally {provider.dispose();}
  });
  it("cancels only the timer, keeping manual answers available; late callbacks cannot answer", async () => {
    const {provider,time} = recoveryFixture();
    try {
      const reply = provider.askUser(request,"s1"); const [stale] = time.callbacks();
      await provider.dispatchTestIntent({type:"cancelQuestionAutoSelect",messageId:"c",data:{sessionId:"s1",requestId:"q"}});
      expect(time.pending()).toBe(0); expect(provider.currentState().sessionViews.s1.questionDeadlines?.q).toBeUndefined();
      stale(); time.advance(300000);
      await provider.dispatchTestIntent({type:"answerQuestion",messageId:"a",data:{sessionId:"s1",requestId:"q",result:{outcome:"answered", answers:expected, cancelled:false}}});
      expect((await reply).result.autoSelected).toBeUndefined();
    } finally {provider.dispose();}
  });
  it("withdraws obsolete timers and never arms an unflagged panel", async () => {
    const {provider,time} = recoveryFixture(); const signal = new AbortController();
    try {
      const reply = provider.askUser(request,"s1",signal.signal); const [stale] = time.callbacks(); signal.abort();
      expect((await reply).result.outcome).toBe("host_disconnected"); expect(time.pending()).toBe(0);
      const next = provider.askUser({...request,requestId:"new", autoSelect:false},"s1");
      stale(); time.advance(300000); expect(time.pending()).toBe(0);
      provider.finalizePendingQuestions("interrupted"); expect((await next).result.outcome).toBe("interrupted");
    } finally {provider.dispose();}
  });
});
