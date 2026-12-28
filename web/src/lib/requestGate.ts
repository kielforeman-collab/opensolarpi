/**
 * Coalescing + short-TTL gate for auxiliary REST refreshes (Phase 1.4).
 *
 * Opening a view used to fire the same batch of fetches from several
 * places at once (App.goView + the view's own onMount), and every
 * navigation re-fetched everything even seconds after the last load.
 * This gate makes concurrent callers share one in-flight run and
 * skips non-forced runs that land within `ttlMs` of the last
 * completed one. Forced runs (sign-in/out, connection switch, a save)
 * always execute — but still coalesce with an identical in-flight run
 * unless they arrive after it started with `force`, in which case
 * they queue one follow-up run so post-save state is never the
 * pre-save snapshot.
 */
export interface RequestGate {
  run<T>(fn: () => Promise<T>, opts?: { force?: boolean }): Promise<T | undefined>;
  /** Forget the TTL timestamp (next non-forced run executes). */
  invalidate(): void;
}

export function createRequestGate(ttlMs: number, now: () => number = Date.now): RequestGate {
  let inFlight: Promise<unknown> | null = null;
  let queuedForce: Promise<unknown> | null = null;
  let lastDoneAt = -Infinity;

  async function execute<T>(fn: () => Promise<T>): Promise<T> {
    try {
      return await fn();
    } finally {
      lastDoneAt = now();
    }
  }

  return {
    run<T>(fn: () => Promise<T>, opts?: { force?: boolean }): Promise<T | undefined> {
      const force = opts?.force ?? false;
      if (inFlight) {
        if (!force) return inFlight as Promise<T>;
        // A forced refresh during an in-flight run must not be
        // satisfied by data fetched before the forcing event (e.g. a
        // save): queue exactly one follow-up, shared by all forcers.
        if (!queuedForce) {
          queuedForce = inFlight
            .catch(() => undefined)
            .then(() => {
              queuedForce = null;
              inFlight = execute(fn);
              return inFlight.finally(() => {
                if (inFlight) inFlight = null;
              });
            });
        }
        return queuedForce as Promise<T>;
      }
      if (!force && now() - lastDoneAt < ttlMs) {
        return Promise.resolve(undefined);
      }
      const p = execute(fn);
      inFlight = p;
      return p.finally(() => {
        if (inFlight === p) inFlight = null;
      }) as Promise<T>;
    },
    invalidate() {
      lastDoneAt = -Infinity;
    }
  };
}

/**
 * Per-resource variant: each key gets its own gate (own TTL
 * timestamp, own in-flight coalescing), so fetching one resource
 * never suppresses a different resource that has not been fetched
 * yet. This is what App's aux refresh needs — views fetch different
 * subsets (Overview skips profiles/sys, Devices skips totals/alerts),
 * and a single shared gate stamped by one view silently dropped the
 * next view's never-fetched resources for the whole TTL window.
 */
export interface KeyedRequestGate<K extends string> {
  run<T>(key: K, fn: () => Promise<T>, opts?: { force?: boolean }): Promise<T | undefined>;
  /** Forget one key's TTL timestamp, or every key's when omitted. */
  invalidate(key?: K): void;
}

export function createKeyedRequestGate<K extends string>(
  ttlMs: number,
  now: () => number = Date.now
): KeyedRequestGate<K> {
  const gates = new Map<K, RequestGate>();
  const gateFor = (key: K): RequestGate => {
    let gate = gates.get(key);
    if (!gate) {
      gate = createRequestGate(ttlMs, now);
      gates.set(key, gate);
    }
    return gate;
  };
  return {
    run(key, fn, opts) {
      return gateFor(key).run(fn, opts);
    },
    invalidate(key) {
      if (key === undefined) {
        for (const gate of gates.values()) gate.invalidate();
      } else {
        gates.get(key)?.invalidate();
      }
    }
  };
}
