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

/**
 * ThemeProvider imports theme.css (the CSS custom property token declarations)
 * exactly once and renders its children wrapped in a context that exposes the
 * current theme name and a setter.
 *
 * Sets `data-theme` on <html> so light-theme CSS can target [data-theme="light"].
 * Currently "dark" is the only real theme; "light" uses the same token values.
 *
 * TODO: persist theme choice via OPFSSettingsStorage (currently in-memory only — resets on reload).
 */
export function ThemeProvider({ children, initialTheme = "dark" }: ThemeProviderProps) {
  const [theme, setTheme] = useState<ThemeName>(initialTheme);

  // Apply data-theme attribute to <html> for CSS theme overrides.
  // Using useEffect ensures no DOM mutation during render (concurrent-React safe).
  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  return (
    <ThemeContext.Provider value={{ theme, setTheme }}>
      {children}
    </ThemeContext.Provider>
  );
}
