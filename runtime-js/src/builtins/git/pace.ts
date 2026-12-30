// How the git tool's own long jobs share the runtime: they pause often, those on one repository take turns, and only
// one job that needs much memory runs at a time.

/** The longest a job runs between pauses. Another conversation's reply takes about ten turns of the event loop. */
const RUN_MS = 20;
/** The most items a tight loop handles between two looks at the clock. A power of two, so `i & CHECK` picks them. */
export const CHECK_ITEMS = 4096;

/** Lets everything else run now and then, and stops the job when the call is cancelled. */
export class Pace {
  private since = Date.now();
  constructor(readonly signal: AbortSignal) {}
  /** Whether it is time to `pause`. */
  due(): boolean {
    return Date.now() - this.since >= RUN_MS;
  }
  /** Rejects with the signal's reason once the call is cancelled. */
  async pause(): Promise<void> {
    await new Promise<void>(resolve => setTimeout(resolve, 0));
    this.signal.throwIfAborted();
    this.since = Date.now();
  }
}

/** Settles with `wait`, or rejects as soon as `signal` is aborted. */
export function orCancelled<T>(wait: Promise<T>, signal: AbortSignal): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const cancel = () => reject(signal.reason);
    if (signal.aborted) return cancel();
    signal.addEventListener("abort", cancel, { once: true });
    wait.then(resolve, reject).finally(() => signal.removeEventListener("abort", cancel));
  });
}

/** Jobs that run one at a time for each key, in the order they came. */
export class Turns {
  private readonly last = new Map<string, Promise<void>>();
  /** Runs `job` when those before it have ended. `waiting` is called when there is one; a cancelled wait gives up its turn. */
  async run<T>(key: string, signal: AbortSignal, job: () => Promise<T>, waiting?: () => void): Promise<T> {
    signal.throwIfAborted();
    const before = this.last.get(key);
    let end!: () => void;
    const ended = new Promise<void>(resolve => (end = resolve));
    const mine = before === undefined ? ended : before.then(() => ended);
    this.last.set(key, mine);
    try {
      if (before !== undefined) {
        waiting?.();
        await orCancelled(before, signal);
      }
      return await job();
    } finally {
      end();
      if (this.last.get(key) === mine) this.last.delete(key);
    }
  }
}

/** Turns on one repository, by its git folder. */
export const repoTurns = new Turns();

/**
 * Turns to fetch into one repository, by its git folder. isomorphic-git reads the shallow boundary before it asks the
 * server and writes it whole after the answer, so of two fetches at once the first one's boundary would be lost. A
 * job that needs both turns takes that of `repoTurns` first.
 */
export const fetchTurns = new Turns();

const large = new Turns();

/** The phase of a job that waits for another large one, or to fetch: what its row says. */
export const WAITING = "Waiting for another git download to finish";

/**
 * Runs `job`, which may take up to `RECEIVE_BUDGET` of the runtime's heap (`receive.ts`), when no other such job runs
 * in any conversation: two at once would not fit. `waiting` is called when it has to wait.
 */
export function largeJob<T>(signal: AbortSignal, job: () => Promise<T>, waiting: () => void): Promise<T> {
  return large.run("", signal, job, waiting);
}
