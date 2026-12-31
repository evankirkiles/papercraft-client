import { DebugSnapshot, PaperClient } from "@paperarium/client";

/** What end-to-end tests drive the engine through, as `globalThis.__paper`. */
export interface PaperTestHandle {
  app: PaperClient;
  snapshot(): DebugSnapshot;
  /** Resolves once the document is loaded and nothing is in flight. */
  whenIdle(): Promise<void>;
}

/** A settled engine has to stay settled for this many frames. */
const IDLE_FRAMES = 2;

export function installTestHandle(app: PaperClient) {
  const isIdle = () => {
    if (!app.attached) return false;
    const { loaded, pending } = app.get_debug_snapshot();
    return loaded && pending === 0;
  };
  const handle: PaperTestHandle = {
    app,
    snapshot: () => app.get_debug_snapshot(),
    whenIdle: () =>
      new Promise((resolve, reject) => {
        let idleFrames = 0;
        const tick = () => {
          try {
            idleFrames = isIdle() ? idleFrames + 1 : 0;
          } catch (err) {
            reject(err);
            return;
          }
          if (idleFrames > IDLE_FRAMES) resolve();
          else requestAnimationFrame(tick);
        };
        tick();
      }),
  };
  (globalThis as unknown as { __paper?: PaperTestHandle }).__paper = handle;
}
