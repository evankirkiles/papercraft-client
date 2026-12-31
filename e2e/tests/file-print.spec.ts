import { readFile } from "node:fs/promises";

import { expect, test } from "../support/test";

test.use({ fixture: "cube-cut" });

test("a saved file opens with the same contents", async ({
  editor,
  openPeer,
  server,
}) => {
  await editor.selectMode("edges");
  await editor.click(await editor.folded(0.5, 0.5, 0.5));
  await editor.press("Alt+KeyS");
  const saved = await editor.snapshot();
  expect(saved.counts.pieces).toBe(5);

  const download = editor.page.waitForEvent("download");
  await editor.press("Meta+KeyS");
  const reopened = await openPeer(
    await server.addFile(await (await download).path())
  );
  expect((await reopened.snapshot()).counts).toEqual(saved.counts);
});

test("prints one PDF page per sheet", async ({ editor }) => {
  const { counts } = await editor.snapshot();
  const download = editor.page.waitForEvent("download");
  await editor.page.getByRole("button", { name: "Print" }).click();
  const pdf = await readFile(await (await download).path(), "latin1");
  expect(pdf.startsWith("%PDF-")).toBe(true);
  expect(pdf.match(/\/Type\s*\/Page\b/g)).toHaveLength(counts.pages);
});
