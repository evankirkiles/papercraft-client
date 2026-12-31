import { ModifierKeys } from "./modifiers";
import { App, Editor, NavigationMode, PressedState } from "./wasm/client";

// TODO: Clean this up
const DOCUMENT_EVENTS = [
  "keydown",
  "keyup",
] as const satisfies (keyof HTMLElementEventMap)[];

/**
 * Whether a key event is aimed at somewhere the user is typing.
 *
 * Key listeners sit on the document, not the canvas, so without this every
 * keystroke into a form field also reaches the engine: typing a name into the
 * text overlay would fire the single-letter binds (grab, rotate, cut...) and
 * `preventDefault` would swallow the character on the way out.
 */
function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
}

const CANVAS_EVENTS = [
  "wheel",
  "pointerdown",
  "pointermove",
  "pointerup",
  "mousedown",
  "mouseup",
  "dblclick",
] as const satisfies (keyof HTMLElementEventMap)[];

/** DOM `MouseEvent.button` code for the middle (wheel) button. */
const MIDDLE_BUTTON = 1;

export class PaperClient
  extends App
  implements
    Pick<
      HTMLCanvasElement,
      `on${(typeof CANVAS_EVENTS | typeof DOCUMENT_EVENTS)[number]}`
    >
{
  private _canvas: HTMLCanvasElement | undefined;
  private abortController: AbortController | undefined;
  private modifiers = new ModifierKeys();
  // Mirrors the engine's navigation mode so the DOM handlers can gate the
  // middle-button drag behavior (autoscroll suppression, pointer capture)
  // without a round-trip into WASM. Kept in sync via `set_navigation_mode`.
  private navigationMode: NavigationMode = NavigationMode.Trackpad;

  /**
   * Whether the canvas is ready. Until it is, `attach` holds the engine
   * borrowed, and calling anything else on it throws.
   */
  public attached = false;

  public editor: Editor = super.get_editor_snapshot();

  /**
   * Registers a callback for editor state changes, refreshing the cached
   * `editor` snapshot (passed directly by Rust - see `on_editor_state_change`)
   * before notifying the caller.
   */
  subscribeEditor(update: () => void) {
    return this.on_editor_state_change((snapshot: Editor) => {
      this.editor = snapshot;
      update();
    }) as unknown as () => void;
  }

  /**
   * Attachs the app to an HTML Canvas.
   *
   * On the Rust side, this retrieves the canvas's GPU context and allocates
   * GPU resources. On the JS side, this attaches listeners to the canvas and
   * to the window for controlling the Rust app.
   */
  async attach(canvas: HTMLCanvasElement) {
    if (this.abortController) return;
    // Calling signal.abort() allows us to remove all listeners
    this.abortController = new AbortController();
    const { signal } = this.abortController;

    await super.attach(canvas);
    this._canvas = canvas;
    this.attached = true;

    // Add event listeners to the canvas
    CANVAS_EVENTS.forEach((type) => {
      const listener = this[`on${type}`].bind(this);
      // @ts-expect-error - This is a really hard type to make
      this._canvas?.addEventListener(type, listener, { signal });
    });

    // Add event listeners to the document
    DOCUMENT_EVENTS.forEach((type) => {
      const listener = this[`on${type}`].bind(this);
      window.document?.addEventListener(type, listener, { signal });
    });

    // When canvas size changes, resize the underlying renderer
    const resizer = new ResizeObserver(([{ contentRect }]) => {
      const dpi = window.devicePixelRatio;
      const { width, height } = contentRect;
      this.resize(width, height, dpi);
    });
    resizer.observe(canvas, { box: "content-box" });
    signal.addEventListener("abort", () => {
      console.log("aborted!");
      resizer.disconnect();
    });

    // Start the animation loop
    const onAnimationFrame: FrameRequestCallback = (dt) => {
      if (signal.aborted) return;
      this.update(dt);
      this.draw(dt);
      requestAnimationFrame(onAnimationFrame);
    };
    requestAnimationFrame(onAnimationFrame);
  }

  /**
   * Removes all event listeners, stops the render loop, and deallocates all the
   * GPU resources of the app, effectively "removing" the app from the canvas.
   */
  unattach() {
    if (!this.abortController) return;
    this.abortController?.abort();
    this.attached = false;
    super.unattach();
  }

  /**
   * Selects the pointer-to-camera scheme, keeping the JS-side mirror in sync
   * with the engine. The persisted preference lives in localStorage on the
   * React side, which calls this on load and on change.
   */
  set_navigation_mode(mode: NavigationMode) {
    this.navigationMode = mode;
    super.set_navigation_mode(mode);
  }

  onpointermove(e: PointerEvent) {
    this.handle_mouse_move(e.offsetX, e.offsetY, e.buttons);
  }

  /**
   * In mouse navigation mode, a middle-button press begins a camera drag.
   * Capturing the pointer keeps the orbit/pan tracking even when the cursor
   * leaves the canvas, and `preventDefault` stops Chrome's middle-click
   * autoscroll from hijacking the gesture.
   */
  onpointerdown(e: PointerEvent) {
    if (this.navigationMode === NavigationMode.Mouse && e.button === MIDDLE_BUTTON) {
      e.preventDefault();
      this._canvas?.setPointerCapture(e.pointerId);
    }
  }

  onpointerup(e: PointerEvent) {
    if (this._canvas?.hasPointerCapture(e.pointerId)) {
      this._canvas.releasePointerCapture(e.pointerId);
    }
  }

  onwheel(e: WheelEvent) {
    this.handle_wheel(e.deltaX, e.deltaY);
    e.stopPropagation();
    e.preventDefault();
  }

  onkeydown(e: KeyboardEvent) {
    if (isTyping(e.target)) return;
    if (this.dispatch_key_event(e.code, PressedState.Pressed)) {
      e.stopPropagation();
      e.preventDefault();
    }

    if (this.modifiers.handledEvent(e)) {
      this.handle_modifiers_changed(this.modifiers.value);
    }
  }

  onkeyup(e: KeyboardEvent) {
    if (isTyping(e.target)) return;
    if (this.dispatch_key_event(e.code, PressedState.Unpressed)) {
      e.stopPropagation();
      e.preventDefault();
    }

    if (this.modifiers.handledEvent(e)) {
      this.handle_modifiers_changed(this.modifiers.value);
    }
  }

  onmousedown(e: MouseEvent) {
    // Chrome starts its middle-click autoscroll on mousedown, so suppress it
    // here (pointerdown's preventDefault does not reliably stop it).
    if (this.navigationMode === NavigationMode.Mouse && e.button === MIDDLE_BUTTON) {
      e.preventDefault();
    }
    this.handle_mouse_button(e.button, PressedState.Pressed);
  }

  onmouseup(e: MouseEvent) {
    this.handle_mouse_button(e.button, PressedState.Unpressed);
  }

  /**
   * Double-clicking a text box opens it for typing.
   *
   * The gesture's clicks have already been through the ordinary press / release
   * path, so the box under the pointer is the selected one by the time this
   * runs and the engine needs no second hit test. Double-clicking anything else
   * is not a text edit and leaves the selection alone.
   *
   * The caret itself lands in the side panel's `<textarea>`, which follows the
   * engine's "box being edited" and focuses itself - the canvas has no caret of
   * its own; see `crates/pp_client/src/text.rs`.
   */
  ondblclick() {
    this.begin_text_edit_at_selection();
  }

  private dispatch_key_event(key: string, pressed: PressedState) {
    return this.handle_key(key, pressed);
  }
}
