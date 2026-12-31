import type { DebugSnapshot } from "@paperarium/client";
import type { Page } from "@playwright/test";

// The type only: importing the module would pull in the WASM package.
import type { PaperTestHandle } from "../../packages/editor/src/lib/testHandle";

declare const __paper: PaperTestHandle;

/** A position on the page, in CSS pixels. */
export interface Point {
  x: number;
  y: number;
}

export type SelectMode = "vertices" | "edges" | "faces" | "pieces";

/** Drives one open editor the way a user would, and reads back its state. */
export class EditorPage {
  constructor(readonly page: Page) {}

  async open(server: string, doc: string) {
    const query = new URLSearchParams({ server, doc });
    await this.page.goto(`/?${query}`);
    await this.page.waitForFunction(() => "__paper" in globalThis);
    await this.whenIdle();
  }

  whenIdle() {
    return this.page.evaluate(() => __paper.whenIdle());
  }

  /** The engine's state, once everything asked of it so far has finished. */
  async snapshot(): Promise<DebugSnapshot> {
    await this.whenIdle();
    return this.page.evaluate(() => __paper.snapshot());
  }

  async selectMode(mode: SelectMode) {
    await this.page.getByLabel(`Select ${mode}`).click();
  }

  async click(at: Point) {
    await this.page.mouse.click(at.x, at.y);
    await this.whenIdle();
  }

  async drag(
    from: Point,
    to: Point,
    { button = "left" }: { button?: "left" | "middle" } = {}
  ) {
    const { mouse } = this.page;
    await mouse.move(from.x, from.y);
    await mouse.down({ button });
    await mouse.move(to.x, to.y, { steps: 8 });
    await mouse.up({ button });
    await this.whenIdle();
  }

  async setMouseNavigation() {
    await this.page.getByLabel("Show settings").click();
    await this.page.getByRole("switch", { name: "Mouse navigation" }).click();
    await this.page.keyboard.press("Escape");
  }

  /** Presses a shortcut, such as `KeyS` or `Meta+Shift+KeyZ`. */
  async press(shortcut: string) {
    await this.page.keyboard.press(shortcut);
    await this.whenIdle();
  }

  undo() {
    return this.press("Meta+KeyZ");
  }

  redo() {
    return this.press("Meta+Shift+KeyZ");
  }

  /** Where a point of the folded model is on screen. */
  folded(x: number, y: number, z: number) {
    return this.project(false, x, y, z);
  }

  /** Where a point of the 2D view is on screen, in cm. The pages run down. */
  flat(x: number, y: number) {
    return this.project(true, x, y, 0);
  }

  private async project(flat: boolean, ...at: [number, number, number]) {
    await this.whenIdle();
    const pos = await this.page.evaluate(
      ([flat, at]) => __paper.app.debug_project(flat, ...at),
      [flat, at] as const
    );
    const canvas = await this.page.locator("canvas").boundingBox();
    if (!pos || !canvas) throw new Error("That view isn't on screen");
    return { x: canvas.x + pos[0], y: canvas.y + pos[1] } satisfies Point;
  }
}
