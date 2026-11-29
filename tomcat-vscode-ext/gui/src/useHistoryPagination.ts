import { useEffect, useRef, useState, type RefObject } from 'react';

const MAX_BOOTSTRAP_FILL_REQUESTS = 4;
const TOP_HISTORY_THRESHOLD_PX = 24;

type Pagination = {
  streamRef: RefObject<HTMLElement | null>;
  sessionId?: string | null;
  hasMore?: boolean;
  loading?: boolean;
  itemCount: number;
  oldestItemId: string | null;
  request(sessionId: string): void;
};

export function useHistoryPagination({streamRef, sessionId, hasMore, loading, itemCount, oldestItemId, request}: Pagination) {
  const send = useRef(request);
  send.current = request;
  const attempts = useRef(0);
  const fromTop = useRef(false);
  const bootstrap = useRef(0);
  const [needsManualPage, setNeedsManualPage] = useState(false);
  useEffect(() => { bootstrap.current = 0; }, [sessionId]);
  useEffect(() => {
    attempts.current = 0;
    fromTop.current = false;
  }, [sessionId, oldestItemId]);

  useEffect(() => {
    const stream = streamRef.current;
    setNeedsManualPage(false);
    if (!stream || !sessionId || !hasMore || loading) return;
    if (fromTop.current) {
      if (attempts.current >= MAX_BOOTSTRAP_FILL_REQUESTS) return;
      attempts.current++;
    } else if (!itemCount || (stream.clientHeight > 0 && stream.scrollHeight <= stream.clientHeight)) {
      if (bootstrap.current >= MAX_BOOTSTRAP_FILL_REQUESTS) {
        setNeedsManualPage(true);
        return;
      }
      bootstrap.current++;
    } else {
      bootstrap.current = 0;
      return;
    }
    send.current(sessionId);
  }, [streamRef, sessionId, hasMore, loading, itemCount, oldestItemId]);

  useEffect(() => {
    const stream = streamRef.current;
    if (!stream || !sessionId || !hasMore) return;
    const onScroll = () => {
      attempts.current = 0;
      fromTop.current = stream.scrollTop <= TOP_HISTORY_THRESHOLD_PX;
      if (fromTop.current && !loading) send.current(sessionId);
    };
    stream.addEventListener('scroll', onScroll);
    return () => stream.removeEventListener('scroll', onScroll);
  }, [streamRef, sessionId, hasMore, loading]);

  return needsManualPage && sessionId && hasMore && !loading ? () => send.current(sessionId) : undefined;
}
