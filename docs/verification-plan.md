# Verification and e2e tests

**Status:** the e2e path runs on macOS. Everything else is still planned.

| Task                 | State                                                                                       |
| -------------------- | ------------------------------------------------------------------------------------------- |
| F1 Toolchain         | Playwright, `pnpm test:rs`, `pnpm test:e2e` and `ci.yml` are in. No Vitest yet              |
| F2 Server seams      | done                                                                                        |
| F3 Client seams      | done                                                                                        |
| F4 Native pp_draw    | not started                                                                                 |
| F5 Fixtures          | `cube.glb` and `cube-cut.glb` are in; `textured.glb` and `boxes.glb` aren't, nor is the PDO |
| F6 Linux gate        | done: SwiftShader works, headed under Xvfb                                                  |
| P0 E2E harness       | done                                                                                        |
| P1 Selection, cuts   | mostly done; no paint select                                                                |
| P2 Transform, camera | both navigation modes; no translate, rotate, scale or frame selection                       |
| P4 File, print       | save and reopen, PDF page count; no page size or margins                                    |
| P6 Multiplayer       | convergence, late join, undo; no concurrent edits or reconnect                              |
| A–E, P3, P5, G       | not started                                                                                 |

The goal: a pull request can't merge if it breaks editing, saving, printing or
multiplayer. The work is split so most of it can run at the same time, with no
two tracks editing the same file.

## Where we are

- 187 Rust unit tests plus 1 doctest pass natively in about 10s: pp_core 90,
  pp_editor 32, pp_save 43 + 1, pp_text 22. pp_server and pp_protocol have none.
- Plain `cargo test` fails, because `.cargo/config.toml` defaults to wasm32.
  `--target host-tuple` works on macOS and should work unchanged on Linux.
- pp_draw doesn't compile natively, so its one test never runs, and pp_client
  can't be tested natively either.
- There are no JS tests, no stories, and no CI checks. The only workflow is the
  deploy, and it is currently failing on `main`.

A spike on macOS showed that real e2e works. These flows ran in headless
Chromium against the real WASM build and the real server:

| Chromium setup                | Load | FPS | Pick a face | 72 DPI PDF |
| ----------------------------- | ---- | --- | ----------- | ---------- |
| Hardware WebGPU               | 4–6s | 61  | works       | 0.1s       |
| SwiftShader (software) WebGPU | 3–5s | 17  | works       | 0.3–0.4s   |

It, and building the harness, settled five things:

- **Use full Chromium** (`channel: "chromium"`) with `--enable-unsafe-webgpu
--use-webgpu-adapter=swiftshader`. Playwright's default headless shell loses
  the device and panics.
- **Pixel baselines come from SwiftShader only.** Idle frames were identical
  within an adapter and different between adapters.
- **Peers need separate browser processes.** Two contexts share a GPU process,
  and with SwiftShader the second can wait forever for a device.
- **Every test needs its own document id.** The server keeps sessions in memory,
  so one run's `scale_mesh(2)` leaked into the next.
- **Linux needs care on two counts.** Many flag sets draw a garbage canvas and
  then lose the device on a GitHub runner, and some only pass once Mesa's Vulkan
  drivers are installed. A headed browser that composites the page on the CPU
  (`--disable-gpu-compositing`) needs nothing extra; the same flags headless
  fail. A headed browser also gets moves from the real X pointer, which corrupt
  drags, so CI's virtual screen is big enough to keep it off the window. That
  setup passed three full suites in a row.

## Principles

1. **Test at the lowest layer that can catch the bug.** Geometry and undo belong
   in Rust. Playwright covers what only exists when everything is wired up.
2. **Assert on state, not pixels.** E2E tests drive real mouse and keyboard
   input, then read a state snapshot. Screenshots are a small separate suite.
3. **No fixed sleeps.** Tests wait on `whenIdle()`.
4. **A known bug gets a failing test first**, marked `#[ignore]` or
   `test.fixme` with a reason, until its fix lands.

## Dependency graph

```
Wave 0 (all parallel)          Wave 1 (all parallel)                 Wave 2
──────────────────────         ───────────────────────────────       ──────────────
(none) ──────────────────────▶ A  pp_core commands
(none) ──────────────────────▶ B  pp_save formats
F1 toolchain, deps, CI ──────▶ D  React components
F2 server seams ─────────────▶ C  server + protocol
F4 native pp_draw ───────────▶ E  draw + print
F1 F2 F3 F5 ─────────────────▶ P0 e2e harness ──▶ P1…P6 e2e flows ─┐
F6 Linux WebGPU gate ─────────────────────────────────────────────┴▶ G gate CI
```

A and B can start immediately. The critical path is F3 → P0 → P flows → G.
Peak width is about six tracks in wave 0–1 and six more once P0 lands.

## Contracts

These are agreed up front so tracks can be written against them before the code
exists. Changing one means telling every track that uses it.

**C1: test handle** (F3 provides; P0–P6 use)

```ts
interface PaperTestHandle {
  app: App; // the raw WASM app
  snapshot(): DebugSnapshot;
  whenIdle(): Promise<void>; // loaded, nothing pending, then two frames
}

interface DebugSnapshot {
  loaded: boolean; // initial document applied
  pending: number; // GPU selection queries + print jobs in flight
  digest: string; // C2
  selection: { verts: number; edges: number; faces: number; pieces: number };
  counts: {
    meshes: number;
    pieces: number;
    cuts: number;
    textBoxes: number;
    imageBoxes: number;
    pages: number;
  };
  undoDepth: number;
  redoDepth: number;
}
```

It is exposed as `globalThis.__paper` when `import.meta.env.DEV` or `VITE_E2E`
is set. `snapshot()` on the Rust side ships in every build, so e2e runs the same
WASM that gets deployed. While `attach()` is awaiting, it holds the `App` borrow
and any other call throws "recursive use of an object", so readiness has to be
tracked in JS until `attach()` resolves.

**C2: `State::digest() -> u64`** (F3 provides; A, C and P6 use). A
deterministic hash of the document, excluding selection because selections are
never synced. Entity ids are included, so it compares peers and undo states.
It does not compare a document with its saved-and-reloaded copy; track B
compares those by content.

**C3: configuration** (F2 and F3 provide; P0 uses)

- Editor: `?doc=<id>&server=<ws url>`, falling back to `VITE_SERVER_URL`, then
  to today's defaults.
- Server example: `PP_ADDR` (port 0 allowed) and `PP_DOCUMENTS`. It prints
  `listening on <addr>` once bound.

**C4: fixtures** (F5 provides; B, C, E and P use). Files live in
`tests/fixtures/`: `cube.glb`, `cube-cut.glb` (with unfolded pieces),
`textured.glb`, `boxes.glb` (text and image boxes) and `ditto-a4.pdo`. The GLBs
are generated and small.

`ditto-a4.pdo` (2.4MB) is a real Pepakura Designer 3 file. It isn't in the repo,
because the model is someone else's work and needs permission to share. Today it imports as 138 vertices, 272 faces, 408 edges, 151 cuts, 15
pieces, 2 images and 17 text boxes on 2 × 2 pages. All 816 unfolded vertices land
within 0.001 mm of where Pepakura recorded them.

## Wave 0: foundation

Six small tasks with separate files, all parallel.

| Task                  | Owns                                                                                                                                      | Done when                                                                                            |
| --------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| **F1 Toolchain**      | root `package.json`, lockfile, `turbo.json`, root `Cargo.toml`, `.nvmrc`, `.github/workflows/ci.yml`, `deploy.yml`, `rust-toolchain.toml` | `pnpm test:rs` and `pnpm test` run; CI runs them plus typecheck, lint and `cargo fmt --check` on PRs |
| **F2 Server seams**   | `crates/pp_server/src/lib.rs`, `examples/local.rs`, its `package.json` and `.cargo/`                                                      | C3 server half works; a test can serve on port 0; no hard-coded `aarch64-apple-darwin`               |
| **F3 Client seams**   | `EngineContext.tsx`, new `pp_client/src/testing.rs`, new `pp_core/src/digest.rs`                                                          | C1, C2 and the C3 editor half work                                                                   |
| **F4 Native pp_draw** | `pp_draw/src/print.rs`, `pp_draw/src/select.rs`                                                                                           | `cargo test --workspace --target host-tuple` compiles and passes                                     |
| **F5 Fixtures**       | `tests/fixtures/`                                                                                                                         | C4 files load; a script regenerates the generated ones                                               |
| **F6 Linux gate**     | a throwaway workflow                                                                                                                      | we know whether SwiftShader WebGPU runs the editor on a GitHub Ubuntu runner                         |

Notes:

- **F1 adds every new dependency at once** (Vitest, Testing Library,
  Playwright, `proptest`, `insta`, a WebSocket client). The lockfile and the root
  manifests would otherwise be the biggest source of conflicts. It also has to
  get the wasm-pack 0.15 bump (`5315096`) onto `main`: 0.14's postinstall gets a
  404, which is what breaks the deploy.
- **F4** fixes three `Send` errors, where `Rc<RefCell<…>>` is captured by
  `map_async` callbacks. Swapping to `Arc<Mutex<…>>` or a cfg'd alias is enough.
- **F6** can use the current build; it needs none of the other tasks. If it
  fails, the fallbacks are Mesa lavapipe through Vulkan, then a macOS or GPU
  runner. Only the CI job changes, not the tests.

## Wave 1: independent tracks

### A. pp_core commands and geometry

_Needs: nothing. C2 makes assertions simpler once it lands._
_Owns: `crates/pp_core/tests/`._

- For every command, `execute → rollback` restores the document and
  `execute → rollback → execute` matches the first execute. Seven of the 14 have
  no tests of their own: make cuts, clear cuts, update flaps, transform pieces,
  transform mesh, scale mesh and select.
- Property test: random command sequences, undone completely and then redone.
- Mesh invariants after every step: each face is in exactly one piece, pieces are
  acyclic, unfolded edge lengths match their 3D lengths.
- Every command survives a serialization round trip and does the same thing.

### B. pp_save formats

_Needs: nothing to start; C4 for the GLB file tests. The PDO needs permission or a stand-in._
_Owns: `crates/pp_save/tests/`._

- `.glb` save → load keeps meshes, cuts, flaps, piece transforms, materials, text
  boxes, image boxes and print layout, compared by content.
- Import snapshot for a plain GLB.
- `ditto-a4.pdo` imports with the counts listed under C4, every piece placed, and
  unfolded vertices within 0.001 mm. The check already exists as `--verify` in
  `examples/pdo_import.rs`; move it into a test. Then save it as GLB, reload, and
  compare.
- The same file reports Arial and Microsoft Sans Serif as substituted fonts.
- Truncated or corrupt input returns an error and never panics.
- PDF structure: page count, page size, embedded image size.

### C. Server and protocol

_Needs: F2. Owns: `crates/pp_server/tests/`, `crates/pp_server/src/session.rs`,
`store.rs`, `crates/pp_protocol/tests/`._

- Protocol messages round trip.
- Over real WebSockets on port 0: join, late join, leave, client counts, and
  malformed messages.
- Convergence: N clients send interleaved commands, then every client and the
  server have the same digest.
- No persistence, on purpose for now: after an edit and a disconnect, the stored
  file is byte-for-byte unchanged. When saving is turned on, replace this with
  edit, restart, rejoin, and the edit is still there.
- A slow client that falls more than 100 messages behind recovers or is
  disconnected, rather than silently going stale.

### D. React components

_Needs: F1. Owns: the `*.test.tsx` files in `packages/editor/src` and
`vitest.config.ts`._

- Vitest and Testing Library with a fake `App`, so no WASM or GPU.
- Main controls, page settings, settings, text style menu, bounds panel, and
  navigation-mode persistence: each reflects the snapshot and calls the right
  method.
- The connecting, connection-failed and no-WebGPU states.

### E. Drawing and print

_Needs: F4 (native half), F1 (browser half). Owns: `crates/pp_draw/tests/`,
`crates/pp_draw/src/engines/`, `crates/pp_client/tests/`._

- Native: parse and validate every WGSL shader with naga, once with only the
  WebGL2 feature set. That would have caught the fallback panic.
- Native: page tiling and print layout maths.
- `wasm-bindgen-test`: keyboard mapping, event dispatch, command stack behaviour
  while disconnected.
- Off-screen native rendering is out of scope. `gpu::Context` owns a `Surface`,
  so it needs a refactor that the Playwright suite makes unnecessary for now.

### P0. E2E harness

_Needs: F1, F2, F3, F5. Owns: `e2e/playwright.config.ts`, `e2e/support/`._

- One server per Playwright worker, on port 0 with a temporary documents folder.
- An `editor` test fixture: copies a C4 file to a fresh document id, opens it and
  waits for `whenIdle()`.
- Helpers for selecting modes, clicking the canvas, dragging and reading the
  snapshot. Fixed viewport, device scale factor 1.
- Any console error or WASM panic fails the test.
- One smoke test: load, click a face, undo.

P0 needs to be small and land quickly, since six tracks wait on it. Flow specs
can be drafted against C1 meanwhile.

### P1–P6. E2E flows

_Need: P0. Each owns one spec file and nothing else._

| Track  | Spec                       | Covers                                                                                                                          |
| ------ | -------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| **P1** | `selection-cuts.spec.ts`   | four selection modes, box and paint select, shift-click, select all, cut (`S`), uncut (`Alt+S`), flap swap (`D`), undo and redo |
| **P2** | `transform-camera.spec.ts` | translate, rotate, scale, cancel with Escape, orbit, pan, zoom, both navigation modes, frame selection                          |
| **P3** | `text-images.spec.ts`      | place, type, restyle, move and delete text; add an image; undo each                                                             |
| **P4** | `file-print.spec.ts`       | `Cmd+S` download reloads to the same content, page size and margins, PDF download has the right pages                           |
| **P5** | `visual.spec.ts`           | about ten SwiftShader screenshots: both viewports, each selection mode, cuts, flaps, text, X-ray                                |
| **P6** | `multiplayer.spec.ts`      | two browser contexts on one document converge, late join, undo while a peer edits, reconnect                                    |

If a flow needs a new helper, keep it in the spec and move it to `e2e/support/`
afterwards, so the flow tracks don't conflict.

## Wave 2: turn on the gate

_G. Needs: F6 and at least one green P track._

- Required on PRs: static checks, Rust tests, component tests, e2e.
- `deploy.yml` runs only after those pass.
- Tests are quarantined after repeated flakes, never retried until green.
- Nightly: more property-test cases, and e2e on hardware WebGPU if we have it.

## Parallelism at run time

```
build-wasm ──▶ e2e shard 1..N   (download the same WASM artifact)
static     ┐
rust       ├── start immediately, don't wait for build-wasm
components ┘
```

- Build the WASM once per run and share it.
- Playwright uses `fullyParallel`. Unique document ids and per-worker servers
  make that safe.
- SwiftShader renders on the CPU, so the worker count has to be measured on CI.
  Prefer more shards over more workers per machine.

## Avoiding merge conflicts

| Shared file                                      | Rule                                                             |
| ------------------------------------------------ | ---------------------------------------------------------------- |
| lockfile, root manifests, `turbo.json`, `ci.yml` | F1 only, then G                                                  |
| `pp_client/src/lib.rs`, `pp_core/src/lib.rs`     | F3 adds one `mod` line to each; `App` methods go in `testing.rs` |
| `EngineContext.tsx`                              | F3 only                                                          |
| `pp_server/src/lib.rs`                           | F2 only                                                          |
| existing Rust `#[cfg(test)]` modules             | left alone; new tests go in `tests/`                             |

## Bugs already found

Saving multiplayer edits is switched off deliberately (`persist()` in
`crates/pp_server/src/session.rs`), so it isn't listed here.

Product fixes, kept separate from the test work. Each gets a failing test in the
track listed.

| Bug                                                                                                                      | Where                                                  | Track |
| ------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------ | ----- |
| The editor panics without WebGPU, because one shader uses `@interpolate(linear)`, which WebGL2 lacks                     | `crates/pp_draw/src/engines/ink/shaders/lines.wgsl:86` | E     |
| Deploys from `main` fail on the wasm-pack 0.14 install                                                                   | fixed by `5315096`, not on `main`                      | F1    |
| A failed send panics the client; editing before the socket opens looks able to trigger it (from reading, not reproduced) | `crates/pp_client/src/command/mod.rs:47`               | E     |
| A client that lags past 100 messages stops receiving updates (from reading, not reproduced)                              | `crates/pp_server/src/session.rs:193`                  | C     |
| `RequestSync` is accepted but not implemented                                                                            | `crates/pp_server/src/session.rs:170`                  | C     |

## Suggested staffing

- **One worker:** F1, F2, F3, F5, P0, P1, then C, A, B and the rest.
- **Three:** (F1, F6, D, G), (F2, C, P6), (F3, F5, P0, P1). A, B, E and P2–P5 go
  to whoever frees up first.
- **Six or more:** one per F task, with A and B starting alongside them. Move to
  C, D, E and P0 as each dependency lands, then fan out over P1–P6.

Each track is one branch and one PR.
