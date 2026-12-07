import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError } from "./client";

interface AsyncState<T> {
  data: T | null;
  error: ApiError | null;
  loading: boolean;
  reload: () => void;
}

/** 只读拉取：挂载即请求，reload() 手动刷新；错误原样保留（含 HTTP 状态码）。 */
export function useAsync<T>(fn: () => Promise<T>, deps: ReadonlyArray<unknown>): AsyncState<T> {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<ApiError | null>(null);
  const [loading, setLoading] = useState(true);
  const [tick, setTick] = useState(0);
  const fnRef = useRef(fn);
  fnRef.current = fn;

  const reload = useCallback(() => setTick((x) => x + 1), []);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    setError(null);
    fnRef
      .current()
      .then((d) => {
        if (alive) setData(d);
      })
      .catch((e: unknown) => {
        if (alive) setError(e instanceof ApiError ? e : new ApiError(0, String(e)));
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, tick]);

  return { data, error, loading, reload };
}

interface MutationState<TReq, TRes> {
  run: (req: TReq) => Promise<TRes>;
  busy: boolean;
  error: ApiError | null;
  data: TRes | null;
  clearError: () => void;
}

/** 写操作：busy/error/data 状态；成功后由调用方决定是否 reload。 */
export function useMutation<TReq, TRes>(
  fn: (req: TReq) => Promise<TRes>,
  onDone?: (res: TRes) => void,
): MutationState<TReq, TRes> {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const [data, setData] = useState<TRes | null>(null);
  const fnRef = useRef(fn);
  const doneRef = useRef(onDone);
  fnRef.current = fn;
  doneRef.current = onDone;

  const run = useCallback(async (req: TReq): Promise<TRes> => {
    setBusy(true);
    setError(null);
    try {
      const res = await fnRef.current(req);
      setData(res);
      doneRef.current?.(res);
      return res;
    } catch (e) {
      const err = e instanceof ApiError ? e : new ApiError(0, String(e));
      setError(err);
      throw err;
    } finally {
      setBusy(false);
    }
  }, []);

  const clearError = useCallback(() => setError(null), []);
  return { run, busy, error, data, clearError };
}
