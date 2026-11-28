import { expect, it, vi } from 'vitest';
import { recoveryFixture } from './errorRecoveryFixture';

it('does not request another older child page during loading and unlocks after failure', async () => {
  const {provider, host} = recoveryFixture();
  const childId = 's1-child-explorer-1';
  const data = {sessionId:'s1', childId};
  let reject!: (error: Error) => void;
  const request = vi.fn().mockResolvedValueOnce({success:true, payload:{sessionId:childId, messages:[], hasMore:true, nextCursor:'before'}})
    .mockImplementationOnce(() => new Promise((_, no) => {reject = no;}))
    .mockResolvedValue({success:true, payload:{sessionId:childId, messages:[], hasMore:false}});
  host.deps.messenger.request = request;
  const older = (messageId: string) => provider.dispatchTestIntent({type:'olderChild', data, messageId});
  try {
    await provider.dispatchTestIntent({type:'viewChild',data,messageId:'open'});
    const pending = older('first');
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(2));
    expect(provider.currentState().sessionViews[childId].historyLoading).toBe(true);
    await older('duplicate');
    expect(request).toHaveBeenCalledTimes(2);
    reject(new Error('page temporarily unavailable'));
    await pending;
    expect(provider.currentState().sessionViews[childId].historyLoading).toBe(false);
    await older('retry');
    expect(request).toHaveBeenCalledTimes(3);
    expect(provider.currentState().sessionViews[childId].hasMoreHistory).toBe(false);
  } finally {provider.dispose();}
});
