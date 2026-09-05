import { NavigationMode } from "@paperarium/client";
import {
  createContext,
  PropsWithChildren,
  useContext,
  useEffect,
  useState,
} from "react";

import { useEngine } from "@/contexts/EngineContext";

/**
 * How pointer input drives the camera:
 * - `trackpad`: scroll orbits/pans, modifiers pick pan/dolly (the default).
 * - `mouse`: Blender-style - middle-drag orbits/pans, scroll dollies/zooms.
 */
export type NavMode = "trackpad" | "mouse";

type NavigationProviderState = {
  navigationMode: NavMode;
  setNavigationMode: (mode: NavMode) => void;
};

const STORAGE_KEY = "pp-navigation-mode";
const DEFAULT_MODE: NavMode = "trackpad";

const NavigationContext = createContext<NavigationProviderState>({
  navigationMode: DEFAULT_MODE,
  setNavigationMode: () => null,
});

export function NavigationProvider({ children }: PropsWithChildren) {
  const engine = useEngine();
  const [navigationMode, setNavigationModeState] = useState<NavMode>(
    () => (localStorage.getItem(STORAGE_KEY) as NavMode) || DEFAULT_MODE
  );

  // Push the mode into the engine whenever it changes or the engine (re)mounts,
  // so a reload replays the persisted preference once the engine is attached.
  useEffect(() => {
    engine?.set_navigation_mode(
      navigationMode === "mouse" ? NavigationMode.Mouse : NavigationMode.Trackpad
    );
  }, [engine, navigationMode]);

  const value: NavigationProviderState = {
    navigationMode,
    setNavigationMode: (mode: NavMode) => {
      localStorage.setItem(STORAGE_KEY, mode);
      setNavigationModeState(mode);
    },
  };

  return (
    <NavigationContext.Provider value={value}>
      {children}
    </NavigationContext.Provider>
  );
}

export const useNavigationMode = () => useContext(NavigationContext);
