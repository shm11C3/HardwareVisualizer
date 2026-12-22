import { getCurrentWindow } from "@tauri-apps/api/window";
import { useSetAtom } from "jotai";
import { useCallback, useEffect, useState } from "react";
import { darkClasses } from "@/consts/style";
import type { Theme } from "@/rspc/bindings";
import { currentThemeAtom } from "@/store/theme";

const defaultTheme = ["dark", "light"];

export const useColorTheme = (theme: Theme) => {
  const setCurrentTheme = useSetAtom(currentThemeAtom);
  const [systemTheme, setSystemTheme] = useState<"dark" | "light">("light");

  const listenTheme = useCallback(async () => {
    const unlisten = await getCurrentWindow().onThemeChanged(
      ({ payload: theme }) => {
        setSystemTheme(theme === "dark" ? "dark" : "light");
      },
    );

    return () => {
      unlisten();
    };
  }, []);

  useEffect(() => {
    void getCurrentWindow()
      .theme()
      .then((t) => setSystemTheme(t === "dark" ? "dark" : "light"));

    const cleanup = listenTheme();
    return () => {
      void cleanup.then((f) => f());
    };
  }, [listenTheme]);

  const applyTheme = useCallback(
    (theme: Exclude<Theme, "system">) => {
      document.documentElement.classList.add(theme);
      setCurrentTheme(theme);
    },
    [setCurrentTheme],
  );

  useEffect(() => {
    document.documentElement.classList.remove(...defaultTheme);
    document.documentElement.dataset["theme"] = "";

    // Apply System Theme
    if (theme === "system") {
      applyTheme(systemTheme);
      return;
    }

    // Apply Dark / Light Theme
    if (defaultTheme.includes(theme)) {
      applyTheme(theme);
      return;
    }

    // Apply Other Theme
    if (darkClasses.includes(theme)) {
      applyTheme("dark");
    }

    document.documentElement.dataset["theme"] = theme;
  }, [theme, systemTheme, applyTheme]);
};
