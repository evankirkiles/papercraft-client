import { Viewport } from "@paperarium/client";

import { Spinner } from "@/components/ui/spinner";
import { useEditor } from "@/contexts/EditorContext";

import { Upload } from "./useImageDrop";

/**
 * A slot of the engine's viewport slotmap. `Layout` isn't in the generated
 * bindings, so the snapshot arrives untyped from `layout` down; naming the slot
 * shape here gets the types back.
 */
type ViewportSlot = { value: Viewport; version: number } | null;

interface ImageDropTargetProps {
  isDragging: boolean;
  uploads: Upload[];
}

/**
 * The visual half of a drop: which viewports will accept the file, and a
 * spinner where each one landed.
 *
 * Purely decorative - it must never take pointer events, or it would block the
 * canvas underneath.
 */
export default function ImageDropTarget({
  isDragging,
  uploads,
}: ImageDropTargetProps) {
  const editor = useEditor();
  const dpr: number = editor?.layout.dpr || 1;
  const viewports: ViewportSlot[] = editor?.layout.viewports ?? [];

  return (
    <div className="absolute inset-0 z-10 pointer-events-none">
      {/* Only the 2D page views take images, so say so by highlighting them
          rather than letting a drop onto the 3D view fail silently. */}
      {isDragging &&
        viewports.map((slot, i) => {
          if (slot?.value?.content !== "Cutting") return null;
          const { area } = slot.value.bounds;
          return (
            <div
              key={i}
              className="absolute rounded-md border-2 border-dashed border-primary/70 bg-primary/5"
              style={{
                left: area.x / dpr,
                top: area.y / dpr,
                width: area.width / dpr,
                height: area.height / dpr,
              }}
            />
          );
        })}
      {uploads.map(({ id, x, y }) => (
        <div
          key={id}
          className="absolute -translate-x-1/2 -translate-y-1/2 rounded-full bg-background/80 p-2 shadow"
          style={{ left: x, top: y }}
        >
          <Spinner />
        </div>
      ))}
    </div>
  );
}
