import { init, PaperClient, SyncConnectionConfig } from "@paperarium/client";
import { useQuery } from "@tanstack/react-query";
import { createContext, PropsWithChildren, useContext } from "react";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import { getConnection } from "@/lib/connection";
import { installTestHandle } from "@/lib/testHandle";

export const EngineContext = createContext<PaperClient | undefined>(undefined);
export const useEngine = () => useContext(EngineContext);

export function EngineProvider({ children }: PropsWithChildren) {
  const { data: app, isPending } = useQuery({
    queryKey: ["app"],
    queryFn: () =>
      init().then((output) => {
        output.__wbindgen_start();
        output.install_logging();
        const app = new PaperClient();
        // A handle for poking at the engine from the devtools console. Dev
        // only: the engine is otherwise reachable exclusively through this
        // context, which makes anything not rendered by React impossible to
        // inspect or drive by hand.
        if (import.meta.env.DEV) {
          (globalThis as unknown as { paperclient?: PaperClient }).paperclient =
            app;
        }
        if (import.meta.env.DEV || import.meta.env.VITE_E2E) {
          installTestHandle(app);
        }
        // Connect to multiplayer server (to move out of here, eventually)
        const { server, doc } = getConnection();
        const config = new SyncConnectionConfig(server, doc);
        app.load_live(config);
        return app;
      }),
    refetchOnReconnect: false,
    refetchOnWindowFocus: false,
  });

  if (isPending) {
    return (
      <div className="flex h-screen w-screen items-center justify-center">
        <Alert className="max-w-md">
          <Spinner />
          <AlertTitle>Loading Engine</AlertTitle>
          <AlertDescription>
            Downloading and initializing the Papercraft engine...
          </AlertDescription>
        </Alert>
      </div>
    );
  }

  return (
    <EngineContext.Provider value={app}>{children}</EngineContext.Provider>
  );
}
