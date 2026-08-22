import { DragEvent, RefObject, useCallback, useRef, useState } from "react";

import { useEngine } from "@/contexts/EngineContext";

/** An image being read off disk, positioned where it was dropped. */
export interface Upload {
  id: number;
  x: number;
  y: number;
}

/**
 * How far each image in a multi-file drop is nudged from the last, so a batch
 * lands as a fanned-out stack rather than one pile you can only move one at a
 * time.
 */
const STAGGER_PX = 16;

/**
 * Drag-and-drop of images onto the pages.
 *
 * The listeners go on a wrapper rather than an overlay, because the canvas
 * underneath needs its own pointer events - an element sitting over it to catch
 * drops would swallow every click as well.
 */
export function useImageDrop(canvasRef: RefObject<HTMLCanvasElement | null>) {
  const engine = useEngine();
  const [isDragging, setIsDragging] = useState(false);
  const [uploads, setUploads] = useState<Upload[]>([]);
  // Drag events fire for every child element the cursor crosses, so a plain
  // enter/leave pair flickers. Counting depth is the usual fix.
  const depth = useRef(0);
  const nextId = useRef(0);

  const carriesFiles = (e: DragEvent) => e.dataTransfer.types.includes("Files");

  const onDragEnter = useCallback((e: DragEvent) => {
    if (!carriesFiles(e)) return;
    depth.current += 1;
    setIsDragging(true);
  }, []);

  const onDragLeave = useCallback((e: DragEvent) => {
    if (!carriesFiles(e)) return;
    depth.current = Math.max(0, depth.current - 1);
    if (depth.current === 0) setIsDragging(false);
  }, []);

  const onDragOver = useCallback((e: DragEvent) => {
    if (!carriesFiles(e)) return;
    // Without this the browser navigates to the file instead of dropping it
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
  }, []);

  const onDrop = useCallback(
    async (e: DragEvent) => {
      depth.current = 0;
      setIsDragging(false);
      // Read the files out synchronously: the DataTransfer is only valid for
      // the duration of the event handler.
      const files = Array.from(e.dataTransfer.files).filter((file) =>
        file.type.startsWith("image/")
      );
      if (!files.length || !engine || !canvasRef.current) return;
      e.preventDefault();

      const rect = canvasRef.current.getBoundingClientRect();
      const origin = { x: e.clientX - rect.left, y: e.clientY - rect.top };

      await Promise.all(
        files.map(async (file, i) => {
          const id = nextId.current++;
          const at = {
            x: origin.x + i * STAGGER_PX,
            y: origin.y + i * STAGGER_PX,
          };
          setUploads((current) => [...current, { id, ...at }]);
          try {
            const bytes = new Uint8Array(await file.arrayBuffer());
            // Yield once more before handing over: decoding happens
            // synchronously inside the engine and blocks the main thread, so
            // the spinner has to be on screen first. A timer rather than
            // `requestAnimationFrame`, which never fires while the tab is in
            // the background - the upload would hang there until it resurfaced.
            await new Promise((resolve) => setTimeout(resolve, 0));
            engine.add_image(bytes, at.x, at.y);
          } catch (error) {
            console.warn(`Could not place ${file.name}:`, error);
          } finally {
            setUploads((current) => current.filter((upload) => upload.id !== id));
          }
        })
      );
    },
    [canvasRef, engine]
  );

  return {
    dropHandlers: { onDragEnter, onDragLeave, onDragOver, onDrop },
    isDragging,
    uploads,
  };
}
