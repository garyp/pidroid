// Stub for @earendil-works/pi-tui — TUI-only library not used in WebView context.
// Exports no-op values so pi-coding-agent tool code can import it without throwing.

const notAvailable = (name: string): ((...args: unknown[]) => never) =>
  (..._args: unknown[]): never => {
    throw new Error(`pi-tui.${name} is not available in PiDroid's WebView runtime`);
  };

const noop = () => undefined;

// Components
export const Text = noop;
export const Box = noop;
export const Container = noop;
export const Spacer = noop;
export const TruncatedText = noop;
export const TUI = noop;
export const Editor = noop;
export const Input = noop;
export const Loader = noop;
export const CancellableLoader = noop;
export const Image = noop;
export const Markdown = noop;
export const SelectList = noop;
export const SettingsList = noop;

// Autocomplete
export const CombinedAutocompleteProvider = noop;

// Keybindings
export const getKeybindings = () => ({});
export const setKeybindings = noop;
export const KeybindingsManager = noop;
export const TUI_KEYBINDINGS = {};

// Fuzzy
export const fuzzyFilter = notAvailable("fuzzyFilter");
export const fuzzyMatch = notAvailable("fuzzyMatch");

// Keys
export const Key = notAvailable("Key");
export const parseKey = notAvailable("parseKey");
export const matchesKey = notAvailable("matchesKey");
export const decodeKittyPrintable = notAvailable("decodeKittyPrintable");
export const isKeyRelease = notAvailable("isKeyRelease");
export const isKeyRepeat = notAvailable("isKeyRepeat");
export const isKittyProtocolActive = notAvailable("isKittyProtocolActive");
export const setKittyProtocolActive = notAvailable("setKittyProtocolActive");

// Terminal
export const ProcessTerminal = noop;
export const StdinBuffer = noop;

// Terminal image
export const getCapabilities = () => ({ images: false, unicode: false });
export const setCapabilities = noop;
export const resetCapabilitiesCache = noop;
export const detectCapabilities = notAvailable("detectCapabilities");
export const getImageDimensions = () => null;
export const getPngDimensions = notAvailable("getPngDimensions");
export const getJpegDimensions = notAvailable("getJpegDimensions");
export const getGifDimensions = notAvailable("getGifDimensions");
export const getWebpDimensions = notAvailable("getWebpDimensions");
export const getCellDimensions = notAvailable("getCellDimensions");
export const setCellDimensions = notAvailable("setCellDimensions");
export const calculateImageRows = notAvailable("calculateImageRows");
export const encodeKitty = notAvailable("encodeKitty");
export const encodeITerm2 = notAvailable("encodeITerm2");
export const renderImage = notAvailable("renderImage");
export const deleteKittyImage = notAvailable("deleteKittyImage");
export const deleteAllKittyImages = notAvailable("deleteAllKittyImages");
export const allocateImageId = notAvailable("allocateImageId");
export const hyperlink = notAvailable("hyperlink");
export const imageFallback = (s: string) => s;

// Utils
export const truncateToWidth = (s: string) => s;
export const visibleWidth = (s: string) => s.length;
export const wrapTextWithAnsi = notAvailable("wrapTextWithAnsi");

// Constants
export const CURSOR_MARKER = "";
export const isFocusable = notAvailable("isFocusable");

export default {
  Text, Box, Container, Spacer, TruncatedText, TUI, Editor, Input, Loader, CancellableLoader,
  Image, Markdown, SelectList, SettingsList, CombinedAutocompleteProvider,
  getKeybindings, setKeybindings, KeybindingsManager, TUI_KEYBINDINGS,
  fuzzyFilter, fuzzyMatch,
  Key, parseKey, matchesKey, decodeKittyPrintable, isKeyRelease, isKeyRepeat,
  isKittyProtocolActive, setKittyProtocolActive,
  ProcessTerminal, StdinBuffer,
  getCapabilities, setCapabilities, resetCapabilitiesCache, detectCapabilities,
  getImageDimensions, getPngDimensions, getJpegDimensions, getGifDimensions, getWebpDimensions,
  getCellDimensions, setCellDimensions, calculateImageRows,
  encodeKitty, encodeITerm2, renderImage, deleteKittyImage, deleteAllKittyImages,
  allocateImageId, hyperlink, imageFallback,
  truncateToWidth, visibleWidth, wrapTextWithAnsi,
  CURSOR_MARKER, isFocusable,
};
