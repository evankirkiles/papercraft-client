import { expect, test } from "../support/test";

test("opens a document, selects a face and undoes it", async ({ editor }) => {
  const opened = await editor.snapshot();
  expect(opened.counts).toMatchObject({ meshes: 1, pieces: 0, cuts: 0 });
  expect(opened.undoDepth).toBe(0);

  await editor.selectMode("faces");
  await editor.click(await editor.folded(0.2, -0.2, 1));
  const selected = await editor.snapshot();
  expect(selected.selection.faces).toBe(1);
  expect(selected.undoDepth).toBe(1);

  await editor.undo();
  const undone = await editor.snapshot();
  expect(undone.selection.faces).toBe(0);
  expect(undone).toMatchObject({ undoDepth: 0, redoDepth: 1 });
});
