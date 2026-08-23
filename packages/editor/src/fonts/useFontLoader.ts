import { useEffect } from "react";

import { useEngine } from "@/contexts/EngineContext";
import { FONTS } from "@/fonts";

/** How often to ask the engine whether a document wants a face we haven't got. */
const POLL_MS = 500;

/**
 * Fetches font files the engine asks for and hands them to the shaper.
 *
 * Only the default family is compiled into the wasm binary; the rest are served
 * from `public/fonts` and loaded on demand. That keeps ~150 KB of glyphs out of
 * a binary that most documents would never use them from, at the cost of a
 * document briefly rendering in the fallback face when it is first opened.
 *
 * Polled rather than pushed because the need arises inside the engine - a
 * loaded document, an undo, or a peer's edit can all name a face nobody asked
 * for - and there is no callback out of it for that. The poll is cheap: the
 * engine hands back an empty list unless something is actually missing.
 */
export function useFontLoader() {
  const engine = useEngine();

  useEffect(() => {
    if (!engine) return;
    let cancelled = false;
    // Families already tried, so a face that fails to load - or that simply
    // isn't one of ours - is not re-fetched every tick forever.
    const attempted = new Set<string>();

    const load = async (family: string) => {
      attempted.add(family);
      const file = FONTS.find((f) => f.family === family)?.file;
      // No file means either a family we don't ship - a `.pdo` naming a Windows
      // font, say - or the default, which is already in the binary.
      if (!file) return;
      try {
        const res = await fetch(file);
        if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
        const bytes = new Uint8Array(await res.arrayBuffer());
        if (cancelled) return;
        engine.register_font(bytes);
      } catch (err) {
        console.warn(`could not load the font "${family}"`, err);
      }
    };

    const timer = setInterval(() => {
      let missing: string[];
      try {
        missing = engine.get_missing_fonts();
      } catch {
        return; // engine still attaching; retry next tick
      }
      missing.filter((f) => !attempted.has(f)).forEach(load);
    }, POLL_MS);

    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [engine]);
}
