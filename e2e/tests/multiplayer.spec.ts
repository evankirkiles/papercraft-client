import { expect, test } from "../support/test";

test("two people editing one document see the same thing", async ({
  editor,
  openPeer,
}) => {
  const peer = await openPeer();
  const { digest: opened } = await editor.snapshot();
  expect((await peer.snapshot()).digest).toBe(opened);

  await editor.selectMode("edges");
  await editor.click(await editor.folded(0.5, 0.5, 0.5));
  await editor.press("KeyS");
  const { digest: cut } = await editor.snapshot();
  expect(cut).not.toBe(opened);
  await expect.poll(async () => (await peer.snapshot()).digest).toBe(cut);

  // Selections are each person's own
  expect((await peer.snapshot()).selection.edges).toBe(0);

  // Someone who joins late gets the edit too
  const late = await openPeer();
  expect((await late.snapshot()).digest).toBe(cut);

  await editor.undo();
  for (const other of [peer, late]) {
    await expect.poll(async () => (await other.snapshot()).digest).toBe(opened);
  }
});
