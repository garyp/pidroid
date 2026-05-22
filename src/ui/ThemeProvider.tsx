import { createContext, useContext, useState, useEffect, type ReactNode } from "react";
import "./theme.css";

export type ThemeName = "dark" | "light";

interface ThemeContextValue {
  theme: ThemeName;
  setTheme: (name: ThemeName) => void;
}

const ThemeContext = createContext<ThemeContextValue>({ theme: "dark", setTheme: () => {} });

export function useTheme(): ThemeContextValue {
  return useContext(ThemeContext);
}

interface ThemeProviderProps {
  children: ReactNode;
  initialTheme?: ThemeName;
}

const THEME_STORAGE_KEY = "pidroid.theme";

function readStoredTheme(): ThemeName | null {
  try {
    const stored = localStorage.getItem(THEME_STORAGE_KEY);
    if (stored === "dark" || stored === "light") return stored;
  } catch {
    // localStorage unavailable (e.g. restricted context) — fall through
  }
  return null;
}

function writeStoredTheme(theme: ThemeName): void {
  try {
    localStorage.setItem(THEME_STORAGE_KEY, theme);
  } catch {
    // localStorage unavailable — ignore silently
  }
}

/**
 * ThemeProvider imports theme.css (the CSS custom property token declarations)
 * exactly once and renders its children wrapped in a context that exposes the
 * current theme name and a setter.
 *
 * Sets `data-theme` on <html> so light-theme CSS can target [data-theme="light"].
 * Currently "dark" is the only real theme; "light" uses the same token values.
 *
 * Theme choice is persisted to localStorage under key "pidroid.theme" so it
 * survives reloads and WebView restarts (Android backs localStorage with SQLite).
 */
export function ThemeProvider({ children, initialTheme = "dark" }: ThemeProviderProps) {
  const [theme, setThemeState] = useState<ThemeName>(() => readStoredTheme() ?? initialTheme);

  // Apply data-theme attribute to <html> for CSS theme overrides.
  // Using useEffect ensures no DOM mutation during render (concurrent-React safe).
  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  const setTheme = (name: ThemeName) => {
    writeStoredTheme(name);
    setThemeState(name);
  };

  return (
    <ThemeContext.Provider value={{ theme, setTheme }}>
      {children}
    </ThemeContext.Provider>
  );
}
