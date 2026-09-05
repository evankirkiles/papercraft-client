import type { SelectedText, TextAlign, TextStyle } from "@paperarium/client";
import { useCallback, useEffect, useRef, useState } from "react";

import { useEngine } from "@/contexts/EngineContext";
import { FONT_SIZES, FONTS, fontStack } from "@/fonts";

/**
 * The words, font, size, color and leading of the selected text box.
 *
 * Most of the style knobs are the ones Pepakura exposes on a text record, which
 * is the set a `.pdo` can round-trip: there is no bold or italic to offer. The
 * last two - alignment, and whether the box wraps at a fixed width - have no
 * `.pdo` counterpart and are simply lost on an export there.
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

// Every field that can change has to be in here: the poll below compares on
// this string alone, so a knob the key doesn't mention would never make it back
// into the panel after an undo or a peer's edit.
function styleKey(s: TextStyle): string {
  return [
    s.font_family,
    s.size_pt,
    s.line_spacing_cm,
    s.color.join(","),
    s.align,
    s.wrap_width_cm ?? "auto",
  ].join("|");
}

const ALIGNMENTS: { value: TextAlign; label: string; lines: number[] }[] = [
  { value: "Left", label: "Align left", lines: [1, 0.6, 0.85, 0.5] },
  { value: "Center", label: "Align center", lines: [1, 0.6, 0.85, 0.5] },
  { value: "Right", label: "Align right", lines: [1, 0.6, 0.85, 0.5] },
];

/** Four stacked rules, flushed the way the alignment they stand for is. */
function AlignIcon({ align, lines }: { align: TextAlign; lines: number[] }) {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      {lines.map((width, i) => {
        const length = width * 16;
        const x =
          align === "Left" ? 4 : align === "Right" ? 20 - length : 12 - length / 2;
        return (
          <rect key={i} x={x} y={4 + i * 4.5} width={length} height={2} fill="currentColor" />
        );
      })}
    </svg>
  );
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
  // ...and the same for the wrap width.
  const [widthDraft, setWidthDraft] = useState("");
  const editingWidth = useRef(false);
  // The box the engine says is open for typing, polled alongside the selection.
  // Kept in state rather than read on demand because it is what the focus
  // effect below keys on: a double click opens a box that is *already*
  // selected, so nothing about `selected` changes and only this does.
  const [editingId, setEditingId] = useState<string | null>(null);

  useEffect(() => {
    if (!engine) return;
    let raf: number;
    const tick = () => {
      try {
        const next = engine.get_selected_text() ?? null;
        setEditingId(engine.get_editing_text_box() ?? null);
        const key = next ? `${next.id}|${next.content}|${styleKey(next.style)}` : "";
        if (key !== lastKey.current) {
          lastKey.current = key;
          setSelected(next);
          if (next && !editingLeading.current) {
            setLeadingDraft(next.style.line_spacing_cm.toFixed(2));
          }
          if (next && !editingContent.current) setContentDraft(next.content);
          if (next && !editingWidth.current) {
            // An auto-sized box has no width of its own to show, so the field
            // previews the width it would take on if it were fixed: whatever it
            // currently measures.
            setWidthDraft(
              (next.style.wrap_width_cm ?? next.width_cm).toFixed(2)
            );
          }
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

  // Puts the caret in the content field, at the end of whatever is already
  // there, so typing continues the text rather than pushing it along in front
  // of the cursor. `focus()` alone leaves the caret wherever the browser last
  // had it, which for a field that has just been handed a different box's
  // words is position zero.
  const focusContent = useCallback(() => {
    const field = contentRef.current;
    if (!field || document.activeElement === field) return;
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
  }, []);

  // A box the engine says is mid-edit was just opened for typing - placed by
  // `T` or the toolbar, or double-clicked on the canvas - so put the caret in
  // the field rather than making the user find it. Anything else leaves focus
  // where the user put it.
  useEffect(() => {
    if (!selected || editingId !== selected.id) return;
    focusContent();
  }, [editingId, selected, focusContent]);

  // Enter on a selected box is the keyboard way into the same field. The canvas
  // has focus at that point, so this listens at the document.
  useEffect(() => {
    if (!selected) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Enter") return;
      const target = e.target as HTMLElement | null;
      if (target && /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName)) return;
      e.preventDefault();
      focusContent();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [selected, focusContent]);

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
            // Escape puts the box back as it was, and Enter keeps it. Both
            // then blur, which is what hands the canvas its keyboard binds
            // back: the engine's key listeners sit on the document and stand
            // down while a field has focus.
            if (e.key === "Escape") {
              engine?.cancel_text_edit();
              e.currentTarget.blur();
            }
            // Enter finishes the edit, since that is what it does in every
            // other field here. A newline is still one keystroke away, on
            // Shift+Enter, and the box keeps whatever was typed either way -
            // the blur commits it.
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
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
        <span className="block text-[10px] uppercase tracking-wide text-muted-foreground/70">
          Align
        </span>
        <div className="flex" role="group" aria-label="Align">
          {ALIGNMENTS.map(({ value, label, lines }) => (
            <button
              key={value}
              type="button"
              aria-label={label}
              aria-pressed={style.align === value}
              title={label}
              className={`flex flex-1 items-center justify-center border py-1 first:border-r-0 last:border-l-0 hover:bg-accent ${
                style.align === value
                  ? "bg-accent text-accent-foreground"
                  : "bg-background"
              }`}
              onClick={() => apply({ ...style, align: value })}
            >
              <AlignIcon align={value} lines={lines} />
            </button>
          ))}
        </div>
      </div>

      {/* A box either sizes itself to its longest line, or wraps at a width the
          user drew or typed. Unticking keeps the words and drops only the wrap,
          so it is never a destructive change. */}
      <div className="space-y-0.5">
        <label className="flex items-center gap-1.5 text-[10px] uppercase tracking-wide text-muted-foreground/70">
          <input
            type="checkbox"
            className="size-3"
            checked={style.wrap_width_cm != null}
            onChange={(e) =>
              apply({
                ...style,
                // Ticking it on adopts the width the box already has, so the
                // text doesn't jump the moment the box is made fixed.
                wrap_width_cm: e.target.checked
                  ? (style.wrap_width_cm ?? selected.width_cm)
                  : undefined,
              })
            }
          />
          Fixed width (cm)
        </label>
        <input
          id="text-width"
          type="number"
          min={0.1}
          step={0.5}
          disabled={style.wrap_width_cm == null}
          className={`${INPUT_CLASS} tabular-nums disabled:opacity-40`}
          value={widthDraft}
          onFocus={() => {
            editingWidth.current = true;
          }}
          onChange={(e) => setWidthDraft(e.target.value)}
          onBlur={() => {
            editingWidth.current = false;
            const value = parseFloat(widthDraft);
            const current = style.wrap_width_cm;
            if (!Number.isFinite(value) || value <= 0) {
              setWidthDraft((current ?? selected.width_cm).toFixed(2));
              return;
            }
            if (current == null || Math.abs(value - current) < 1e-6) return;
            apply({ ...style, wrap_width_cm: value });
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
        />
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
