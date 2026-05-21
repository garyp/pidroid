import { type ReactNode } from "react";
import "./theme.css";

export type ThemeName = "dark";

interface ThemeProviderProps {
  theme?: ThemeName;
  children: ReactNode;
}

/**
 * ThemeProvider imports theme.css (the CSS custom property token declarations)
 * exactly once and renders its children.
 *
 * Dark is the only theme in Phase 8. Tokens are declared on :root, so no class
 * needs to be applied to <html>. A future light theme would swap tokens by
 * adding a class (e.g. `document.documentElement.classList.toggle("light")`).
 */
export function ThemeProvider({ children }: ThemeProviderProps) {
  // TODO: when a light theme is added, toggle a class on document.documentElement
  // based on the `theme` prop. For now dark-only tokens live on :root.
  return <>{children}</>;
}
