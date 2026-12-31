const DEFAULT_SERVER = "ws://localhost:8080";
const DEFAULT_DOC = "Ekans-Letter";

/**
 * Which document to open, and where from: `?doc=<id>&server=<ws url>`.
 */
export function getConnection() {
  const params = new URLSearchParams(window.location.search);
  return {
    server:
      params.get("server") ??
      (import.meta.env.VITE_SERVER_URL as string | undefined) ??
      DEFAULT_SERVER,
    doc: encodeURIComponent(params.get("doc") ?? DEFAULT_DOC),
  };
}
