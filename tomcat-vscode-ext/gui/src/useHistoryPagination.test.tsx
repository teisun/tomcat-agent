import { act, renderHook } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useHistoryPagination } from './useHistoryPagination';

it('stops after four retries with an unchanged anchor, then accepts another scroll', () => {
  const stream = document.createElement('section');
  const streamRef = {current: stream};
  const request = vi.fn();
  const {rerender} = renderHook(({loading}) => useHistoryPagination({streamRef, sessionId: 'child', hasMore: true,
    loading, itemCount: 1, oldestItemId: 'anchor', request}), {initialProps: {loading: false}});
  act(() => stream.dispatchEvent(new Event('scroll')));
  const cycle = () => { rerender({loading:true}); rerender({loading:false}); };
  for (let n = 0; n < 8; n++) cycle();
  expect(request).toHaveBeenCalledTimes(5);
  act(() => stream.dispatchEvent(new Event('scroll')));
  expect(request).toHaveBeenCalledTimes(6);
});
