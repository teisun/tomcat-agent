import { expect, it, vi } from 'vitest';
import { recoveryFixture } from './errorRecoveryFixture';

it('rewatches an open Worker once when the same ID restarts',async()=>{
  const {provider,host,emit}=recoveryFixture();const childId='s1-child-worker-1';
  const request=vi.fn().mockResolvedValue({success:true,payload:{sessionId:childId,messages:[],hasMore:false}});
  host.deps.messenger.request=request;
  const row=(state:string,revision:number)=>emit({type:'background.updated',sessionId:'s1',row:{kind:'subagent',type:'worker',id:childId,description:'work',state,revision,startedAt:revision}});
  try {
    await row('completed',2);
    await provider.dispatchTestIntent({type:'viewChild',data:{sessionId:'s1',childId},messageId:'open'});
    await row('running',3);await row('running',4);
    expect(request.mock.calls.filter(([c])=>c.type==='view_child')).toHaveLength(2);
    await emit({type:'session.todos',sessionId:childId,todos:[{id:'new',content:'Resumed task',status:'pending'}]});
    expect(provider.currentState().sessionViews[childId].sessionTodos[0].id).toBe('new');
    expect(provider.currentState().sessionViews.s1.sessionTodos).toEqual([]);
  } finally {provider.dispose();}
});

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
