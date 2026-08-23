/**
 * The faces a text box can be drawn in.
 *
 * Deliberately a short, bundled list rather than whatever the machine happens
 * to have installed. A document names its font by family, so a page authored
 * here has to look the same when it is reopened somewhere else - and that only
 * holds for fonts that travel with the app. Pepakura, which writes bare Windows
 * family names like `Berlin Sans FB` into its `.pdo` files, has exactly this
 * problem in the other direction.
 *
 * Every face here is under the SIL Open Font License; the files sit in
 * `./files` and are declared in `index.css`. The `stack` is what both the
 * rasterizer and the editing overlay set as their CSS `font-family`, so the two
 * always measure the same glyphs.
 */
export interface FontChoice {
  /** The stored `TextStyle.font_family`. Stable: changing it changes documents. */
  family: string;
  /** What the font picker shows. */
  label: string;
  /** The CSS `font-family` value, including a fallback of last resort. */
  stack: string;
  /**
   * Where the TTF the shaper loads is served from, or absent for the family
   * compiled into the engine.
   *
   * The woff2 files beside this list are a different thing: they are what the
   * *browser* renders the picker's previews with. The shaper cannot read woff2,
   * which is a web transport wrapper, so it gets its own TTF copies.
   */
  file?: string;
}

export const FONTS: FontChoice[] = [
  // Inter is compiled into the engine, so it has no file to fetch.
  { family: "Inter", label: "Inter", stack: '"Inter", system-ui, sans-serif' },
  {
    family: "Lora",
    label: "Lora",
    stack: '"Lora", Georgia, serif',
    file: "/fonts/Lora-Regular.ttf",
  },
  {
    family: "JetBrains Mono",
    label: "JetBrains Mono",
    stack: '"JetBrains Mono", ui-monospace, monospace',
    file: "/fonts/JetBrainsMono-Regular.ttf",
  },
  {
    family: "Bebas Neue",
    label: "Bebas Neue",
    stack: '"Bebas Neue", Impact, sans-serif',
    file: "/fonts/BebasNeue-Regular.ttf",
  },
];

/**
 * The CSS stack for a stored family name.
 *
 * Falls back to quoting the name itself, so a document written elsewhere - or
 * imported from a `.pdo` naming a font nobody here has - still renders in
 * *something* rather than failing to draw.
 */
export function fontStack(family: string): string {
  return (
    FONTS.find((f) => f.family === family)?.stack ?? `"${family}", sans-serif`
  );
}

/** The point sizes offered in the style menu. */
export const FONT_SIZES = [8, 10, 12, 14, 18, 24, 32, 48, 64, 96];
