import { expect, test } from "../support/test";

test.describe("selecting", () => {
  test("picks the vertex under the cursor", async ({ editor }) => {
    await editor.click(await editor.folded(0.5, 0.5, 1));
    expect((await editor.snapshot()).selection).toMatchObject({
      verts: 1,
      edges: 0,
      faces: 0,
    });
  });

  test("picks the edge under the cursor", async ({ editor }) => {
    await editor.selectMode("edges");
    await editor.click(await editor.folded(0.5, 0.5, 0.5));
    expect((await editor.snapshot()).selection).toMatchObject({
      edges: 1,
      faces: 0,
    });
  });

  test("shift-click adds and removes faces", async ({ editor }) => {
    const top = await editor.folded(0.2, -0.2, 1);
    const side = await editor.folded(0.5, 0.2, 0.7);
    await editor.selectMode("faces");
    await editor.click(top);
    await editor.page.keyboard.down("Shift");
    await editor.click(side);
    expect((await editor.snapshot()).selection.faces).toBe(2);
    await editor.click(top);
    expect((await editor.snapshot()).selection.faces).toBe(1);
    await editor.page.keyboard.up("Shift");
  });

  test("a box takes only the faces that can be seen", async ({ editor }) => {
    await editor.selectMode("faces");
    const center = await editor.folded(0, 0, 0.5);
    await editor.drag(
      { x: center.x - 130, y: center.y - 130 },
      { x: center.x + 130, y: center.y + 130 }
    );
    // Three sides of two triangles each
    expect((await editor.snapshot()).selection.faces).toBe(6);
  });

  test("selects everything, then nothing", async ({ editor }) => {
    await editor.press("KeyA");
    expect((await editor.snapshot()).selection).toMatchObject({
      verts: 8,
      edges: 18,
      faces: 12,
    });
    await editor.press("Escape");
    expect((await editor.snapshot()).selection).toMatchObject({
      verts: 0,
      edges: 0,
      faces: 0,
    });
  });

  test.describe("pieces", () => {
    test.use({ fixture: "cube-cut" });

    test("takes both faces of a side", async ({ editor }) => {
      await editor.selectMode("pieces");
      await editor.click(await editor.folded(0.2, -0.2, 1));
      expect((await editor.snapshot()).selection.faces).toBe(2);
    });
  });
});

test("cuts an edge, undoes it and redoes it", async ({ editor }) => {
  const { digest: uncut } = await editor.snapshot();
  await editor.selectMode("edges");
  await editor.click(await editor.folded(0.5, 0.5, 0.5));

  await editor.press("KeyS");
  const cut = await editor.snapshot();
  expect(cut.counts.cuts).toBe(1);
  expect(cut.digest).not.toBe(uncut);

  await editor.undo();
  expect(await editor.snapshot()).toMatchObject({
    digest: uncut,
    counts: { cuts: 0 },
  });
  await editor.redo();
  expect((await editor.snapshot()).digest).toBe(cut.digest);
});

test.describe("with every edge cut", () => {
  test.use({ fixture: "cube-cut" });

  test("uncutting an edge joins two pieces", async ({ editor }) => {
    const before = await editor.snapshot();
    expect(before.counts).toMatchObject({ pieces: 6, cuts: 12 });
    await editor.selectMode("edges");
    await editor.click(await editor.folded(0.5, 0.5, 0.5));
    await editor.press("Alt+KeyS");
    expect((await editor.snapshot()).counts).toMatchObject({
      pieces: 5,
      cuts: 11,
    });
    await editor.undo();
    expect((await editor.snapshot()).digest).toBe(before.digest);
  });

  test("swapping a flap twice puts it back", async ({ editor }) => {
    const { digest } = await editor.snapshot();
    await editor.selectMode("edges");
    await editor.click(await editor.folded(0.5, 0.5, 0.5));
    await editor.press("KeyD");
    expect((await editor.snapshot()).digest).not.toBe(digest);
    await editor.press("KeyD");
    expect((await editor.snapshot()).digest).toBe(digest);
  });
});
