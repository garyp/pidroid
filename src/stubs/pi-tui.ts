// Stub for @earendil-works/pi-tui — TUI-only library not used in WebView context.
// Exports no-op values so pi-coding-agent tool code can import it without throwing.

const noop = () => undefined;

export const Text = noop;
export const Box = noop;
export const Container = noop;
export const Spacer = noop;
export const truncateToWidth = (s: string) => s;
export const getKeybindings = () => ({});
export const getCapabilities = () => ({ images: false, unicode: false });
export const getImageDimensions = () => null;
export const imageFallback = (s: string) => s;

export default {
  Text, Box, Container, Spacer, truncateToWidth,
  getKeybindings, getCapabilities, getImageDimensions, imageFallback,
};
