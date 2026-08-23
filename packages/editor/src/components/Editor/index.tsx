import { useEffect, useRef } from "react";

import { useEditor } from "@/contexts/EditorContext";
import { useEngine } from "@/contexts/EngineContext";
import { useFontLoader } from "@/fonts/useFontLoader";

import ImageDropTarget from "./ImageDropTarget";
import Node from "./Node";
import { useImageDrop } from "./useImageDrop";

const CANVAS_ID = "paperarium-engine";

export default function Viewport() {
  const engine = useEngine();
  const editor = useEditor();
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const { dropHandlers, isDragging, uploads } = useImageDrop(canvasRef);
  useFontLoader();
  useEffect(() => {
    if (!canvasRef.current || !engine) return;
    engine.attach(canvasRef.current);
    return () => {};
  }, [engine]);

  return (
    <section
      className="size-full relative overflow-hidden"
      aria-label="Viewport"
      {...dropHandlers}
    >
      <canvas
        className="size-full absolute z-0 outline-none cursor-crosshair"
        id={CANVAS_ID}
        ref={canvasRef}
      />
      {editor && <Node node={editor.layout.root_node} />}
      <ImageDropTarget isDragging={isDragging} uploads={uploads} />
    </section>
  );
}
