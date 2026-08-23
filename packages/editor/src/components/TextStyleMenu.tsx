import type { SelectedText, TextStyle } from "@paperarium/client";
import { useCallback, useEffect, useRef, useState } from "react";

import { useEngine } from "@/contexts/EngineContext";
import { FONT_SIZES, FONTS, fontStack } from "@/fonts";

/**
 * The words, font, size, color and leading of the selected text box.
 *
 * The style knobs are exactly the ones Pepakura exposes on a text record, which
 * is the whole set a `.pdo` can round-trip: there is no bold, italic or
 * alignment to offer.
 *
 * The `<textarea>` is where text is *edited*, rather than an overlay floating
 * over the glyphs. The browser gives us a caret, a selection, a clipboard, an
 * IME and spellcheck for nothing, and putting the field here instead of on the
 * canvas means nothing has to track the box across pans, zooms and rotations,
 * and nothing can cover the text being edited. The canvas stays the only
 * renderer of the text - each keystroke goes straight into the document, so
 * what you see there is already the real thing.
 *
 * Only shown for a single selected box - two boxes in different fonts have no
 * coherent style to display. It reads through a poll for the same reason
 * `PageSettingsMenu` does: text lives on the Rust document state, not in the
 * pushed editor snapshot, so this is also what makes the panel follow an undo,
 * a redo, or a peer's change.
 */

const INPUT_CLASS =
  "w-full rounded-none border bg-background px-1.5 py-1 text-xs focus:outline-none focus:ring-1 focus:ring-ring";

/** `#rrggbb` for the engine's [0,1] triple. */
function toHex(color: number[]): string {
  const to255 = (c: number) =>
    Math.round(Math.min(1, Math.max(0, c)) * 255)
      .toString(16)
      .padStart(2, "0");
  return `#${to255(color[0])}${to255(color[1])}${to255(color[2])}`;
}

/** ...and back. */
function fromHex(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

function styleKey(s: TextStyle): string {
  return `${s.font_family}|${s.size_pt}|${s.line_spacing_cm}|${s.color.join(",")}`;
}

export default function TextStyleMenu() {
  const engine = useEngine();
  const [selected, setSelected] = useState<SelectedText | null>(null);
  const style = selected?.style ?? null;
  const lastKey = useRef<string>("");
  // Free-typed while the user is in the field, so the poll below can't clobber
  // a half-written word. Same guard as the leading field, for the same reason.
  const [contentDraft, setContentDraft] = useState("");
  const editingContent = useRef(false);
  const contentRef = useRef<HTMLTextAreaElement>(null);
  // Free-typed while the user is in the leading field, so the poll below can't
  // clobber a half-entered number.
  const [leadingDraft, setLeadingDraft] = useState("");
  const editingLeading = useRef(false);

  useEffect(() => {
    if (!engine) return;
    let raf: number;
    const tick = () => {
      try {
        const next = engine.get_selected_text() ?? null;
        const key = next ? `${next.id}|${next.content}|${styleKey(next.style)}` : "";
        if (key !== lastKey.current) {
          lastKey.current = key;
          setSelected(next);
          if (next && !editingLeading.current) {
            setLeadingDraft(next.style.line_spacing_cm.toFixed(2));
          }
          if (next && !editingContent.current) setContentDraft(next.content);
        }
      } catch {
        // engine still attaching; retry next frame
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [engine]);

  const apply = useCallback(
    (next: TextStyle) => {
      // The engine restyles now and reshapes on the next frame, which is what
      // resizes the box to fit the new face.
      engine?.set_selected_text_style(next);
    },
    [engine]
  );

  // Each keystroke goes straight into the document for the live preview; the
  // whole edit lands on the undo stack as one entry when the field is left.
  const onContentChange = useCallback(
    (value: string) => {
      if (!engine || !selected) return;
      setContentDraft(value);
      engine.set_text_box_content(selected.id, value);
    },
    [engine, selected]
  );

  // A box the engine says is mid-edit was just placed - by `T` or the toolbar -
  // so put the caret in the field and let the user type, rather than making
  // them find it. Anything else leaves focus where the user put it.
  useEffect(() => {
    if (!engine || !selected) return;
    let editing: string | undefined;
    try {
      editing = engine.get_editing_text_box();
    } catch {
      return;
    }
    if (editing === selected.id && document.activeElement !== contentRef.current) {
      contentRef.current?.focus();
    }
  }, [engine, selected]);

  // Enter on a selected box is the keyboard way into the same field. The canvas
  // has focus at that point, so this listens at the document.
  useEffect(() => {
    if (!selected) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Enter") return;
      const target = e.target as HTMLElement | null;
      if (target && /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName)) return;
      e.preventDefault();
      contentRef.current?.focus();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [selected]);

  if (!style || !selected) return null;

  return (
    <div
      className="absolute top-4 right-4 z-30 w-56 space-y-2 rounded-none border bg-card p-3 shadow-lg"
      aria-label="Text Style Panel"
    >
      <h3 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground/70">
        Text
      </h3>

      <div className="space-y-0.5">
        <label
          htmlFor="text-content"
          className="block text-[10px] uppercase tracking-wide text-muted-foreground/70"
        >
          Content
        </label>
        <textarea
          id="text-content"
          ref={contentRef}
          rows={3}
          className={`${INPUT_CLASS} resize-y font-mono leading-snug`}
          value={contentDraft}
          placeholder="Type here…"
          onFocus={() => {
            editingContent.current = true;
            engine?.begin_text_edit(selected.id);
          }}
          onChange={(e) => onContentChange(e.target.value)}
          onBlur={() => {
            editingContent.current = false;
            engine?.commit_text_edit();
          }}
          onKeyDown={(e) => {
            // Escape puts the box back as it was and hands the canvas its
            // keyboard binds back; Enter has to stay a newline.
            if (e.key === "Escape") {
              engine?.cancel_text_edit();
              e.currentTarget.blur();
            }
          }}
        />
      </div>

      <div className="space-y-0.5">
        <label
          htmlFor="text-font"
          className="block text-[10px] uppercase tracking-wide text-muted-foreground/70"
        >
          Font
        </label>
        <select
          id="text-font"
          className={INPUT_CLASS}
          value={style.font_family}
          style={{ fontFamily: fontStack(style.font_family) }}
          onChange={(e) => apply({ ...style, font_family: e.target.value })}
        >
          {/* A document may name a font we don't bundle - an import, or one
              authored elsewhere. Keep it listed so selecting the box doesn't
              silently rewrite its style to whatever happens to be first. */}
          {!FONTS.some((f) => f.family === style.font_family) && (
            <option value={style.font_family}>
              {style.font_family} (missing)
            </option>
          )}
          {FONTS.map((f) => (
            <option
              key={f.family}
              value={f.family}
              style={{ fontFamily: f.stack }}
            >
              {f.label}
            </option>
          ))}
        </select>
      </div>

      <div className="grid grid-cols-2 gap-2">
        <div className="space-y-0.5">
          <label
            htmlFor="text-size"
            className="block text-[10px] uppercase tracking-wide text-muted-foreground/70"
          >
            Size (pt)
          </label>
          <select
            id="text-size"
            className={`${INPUT_CLASS} tabular-nums`}
            value={String(style.size_pt)}
            onChange={(e) =>
              apply({ ...style, size_pt: Number(e.target.value) })
            }
          >
            {!FONT_SIZES.includes(style.size_pt) && (
              <option value={String(style.size_pt)}>{style.size_pt}</option>
            )}
            {FONT_SIZES.map((size) => (
              <option key={size} value={String(size)}>
                {size}
              </option>
            ))}
          </select>
        </div>

        <div className="space-y-0.5">
          <label
            htmlFor="text-color"
            className="block text-[10px] uppercase tracking-wide text-muted-foreground/70"
          >
            Color
          </label>
          <input
            id="text-color"
            type="color"
            className="h-[26px] w-full cursor-pointer rounded-none border bg-background"
            value={toHex(style.color)}
            onChange={(e) =>
              apply({ ...style, color: fromHex(e.target.value) })
            }
          />
        </div>
      </div>

      <div className="space-y-0.5">
        <label
          htmlFor="text-leading"
          className="block text-[10px] uppercase tracking-wide text-muted-foreground/70"
        >
          Line spacing (cm)
        </label>
        <input
          id="text-leading"
          type="number"
          min={0}
          step={0.05}
          className={`${INPUT_CLASS} tabular-nums`}
          value={leadingDraft}
          onFocus={() => {
            editingLeading.current = true;
          }}
          onChange={(e) => setLeadingDraft(e.target.value)}
          onBlur={() => {
            editingLeading.current = false;
            const value = parseFloat(leadingDraft);
            if (!Number.isFinite(value) || value < 0) {
              setLeadingDraft(style.line_spacing_cm.toFixed(2));
              return;
            }
            if (Math.abs(value - style.line_spacing_cm) < 1e-6) return;
            apply({ ...style, line_spacing_cm: value });
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
        />
      </div>
    </div>
  );
}
