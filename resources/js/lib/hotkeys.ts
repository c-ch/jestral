import { getHotkeyManager } from "@tanstack/hotkeys";

type AppShortcuts = {
  toggleSearch: () => void;
};

export function registerHotkeys({ toggleSearch }: AppShortcuts) {
  const hotkeys = getHotkeyManager();
  const handles = [hotkeys.register("Mod+K", toggleSearch, { requireReset: true })];

  return () => {
    for (const handle of handles) handle.unregister();
  };
}
