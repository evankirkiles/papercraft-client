import type { Point } from "../support/editor";
import { expect, test } from "../support/test";

function expectNear(actual: Point, expected: Point) {
  expect(Math.hypot(actual.x - expected.x, actual.y - expected.y)).toBeLessThan(
    0.5
  );
}

test.describe("mouse navigation", () => {
  test.beforeEach(({ editor }) => editor.setMouseNavigation());

  test("shift-middle-drag keeps the model under the cursor", async ({
    editor,
  }) => {
    // Much nearer than the orbit target, which is what a pan measured at the
    // wrong depth would get wrong
    const from = await editor.folded(0.3, 0.2, 1);
    const to = { x: from.x + 90, y: from.y - 60 };
    await editor.page.keyboard.down("Shift");
    await editor.drag(from, to, { button: "middle" });
    await editor.page.keyboard.up("Shift");
    expectNear(await editor.folded(0.3, 0.2, 1), to);
  });

  test("middle-drag keeps the page under the cursor in 2D", async ({
    editor,
  }) => {
    const from = await editor.flat(5, -5);
    const to = { x: from.x - 70, y: from.y + 40 };
    await editor.drag(from, to, { button: "middle" });
    expectNear(await editor.flat(5, -5), to);
  });

  test("middle-drag orbits around the target", async ({ editor }) => {
    const target = await editor.folded(0, 0, 0.5);
    const corner = await editor.folded(0.5, 0.5, 1);
    await editor.drag(
      target,
      { x: target.x + 80, y: target.y },
      { button: "middle" }
    );
    expectNear(await editor.folded(0, 0, 0.5), target);
    const moved = await editor.folded(0.5, 0.5, 1);
    expect(Math.abs(moved.x - corner.x)).toBeGreaterThan(20);
  });

  test("scrolling zooms the pages toward the cursor", async ({ editor }) => {
    const cursor = await editor.flat(5, -5);
    const other = await editor.flat(8, -5);
    await editor.page.mouse.move(cursor.x, cursor.y);
    await editor.page.mouse.wheel(0, -10);
    await expect
      .poll(async () => (await editor.flat(8, -5)).x)
      .toBeGreaterThan(other.x + 5);
    expectNear(await editor.flat(5, -5), cursor);
  });

  test("is remembered after a reload", async ({ editor }) => {
    await editor.page.reload();
    await editor.page.waitForFunction(() => "__paper" in globalThis);
    const from = await editor.flat(5, -5);
    const to = { x: from.x - 70, y: from.y + 40 };
    await editor.drag(from, to, { button: "middle" });
    expectNear(await editor.flat(5, -5), to);
  });
});

test("scrolling orbits and pans in trackpad navigation", async ({ editor }) => {
  const target = await editor.folded(0, 0, 0.5);
  const corner = await editor.folded(0.5, 0.5, 1);
  const flat = await editor.flat(5, -5);

  await editor.page.mouse.move(target.x, target.y);
  await editor.page.mouse.wheel(40, 0);
  await expect
    .poll(async () => (await editor.folded(0.5, 0.5, 1)).x)
    .not.toBeCloseTo(corner.x, 0);
  expectNear(await editor.folded(0, 0, 0.5), target);

  await editor.page.mouse.move(flat.x, flat.y);
  await editor.page.mouse.wheel(0, 40);
  await expect
    .poll(async () => (await editor.flat(5, -5)).y)
    .toBeLessThan(flat.y - 5);
});
