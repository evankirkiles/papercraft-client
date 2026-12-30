import {
  type Browser,
  type BrowserContext,
  test as base,
} from "@playwright/test";

import { EditorPage } from "./editor";
import { type DocumentServer, type Fixture, startServer } from "./server";

interface Options {
  /** The document `editor` opens. */
  fixture: Fixture;
}

interface Fixtures {
  /** The id of this test's own copy of `fixture`. */
  doc: string;
  /** An editor with `doc` open. */
  editor: EditorPage;
  /** Opens a document, `doc` by default, in a separate browser session. */
  openPeer: (doc?: string) => Promise<EditorPage>;
}

/** Collects the errors a session logs, to be thrown when the test ends. */
function watchErrors(context: BrowserContext) {
  const errors: string[] = [];
  context.on("weberror", (e) => errors.push(String(e.error())));
  context.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  return () => {
    if (errors.length) {
      throw new Error(`The page logged errors:\n${errors.join("\n")}`);
    }
  };
}

export const test = base.extend<Options & Fixtures, { server: DocumentServer }>(
  {
    fixture: ["cube", { option: true }],

    server: [
      // eslint-disable-next-line no-empty-pattern
      async ({}, use) => {
        const server = await startServer();
        await use(server);
        await server.stop();
      },
      { scope: "worker" },
    ],

    // A panic or logged error fails the test, even if what it asserts on held.
    context: async ({ context }, use) => {
      const throwErrors = watchErrors(context);
      await use(context);
      throwErrors();
    },

    doc: async ({ server, fixture }, use) => {
      await use(await server.addDocument(fixture));
    },

    editor: async ({ page, server, doc }, use) => {
      const editor = new EditorPage(page);
      await editor.open(server.url, doc);
      await use(editor);
    },

    openPeer: async (
      { playwright, launchOptions, channel, contextOptions, server, doc },
      use
    ) => {
      const peers: { browser: Browser; throwErrors: () => void }[] = [];
      await use(async (peerDoc = doc) => {
        // A browser of its own, not just a context: contexts share one GPU
        // process, and there one page drawing in software can keep the next
        // from ever getting a device.
        const browser = await playwright.chromium.launch({
          ...launchOptions,
          channel,
        });
        const context = await browser.newContext(contextOptions);
        peers.push({ browser, throwErrors: watchErrors(context) });
        const peer = new EditorPage(await context.newPage());
        await peer.open(server.url, peerDoc);
        return peer;
      });
      for (const { browser } of peers) await browser.close();
      for (const { throwErrors } of peers) throwErrors();
    },
  }
);

export { expect } from "@playwright/test";
