// Stub for @earendil-works/pi-tui — TUI-only library not used in WebView context.
// Exports no-op values so pi-coding-agent tool code can import it without throwing.

const notAvailable = (name: string): ((...args: unknown[]) => never) =>
  (..._args: unknown[]): never => {
    throw new Error(`pi-tui.${name} is not available in PiDroid's WebView runtime`);
  };

const noop = () => undefined;

// Components — these are used as base classes (`class Foo extends Container`)
// inside pi-coding-agent's tool renderers and others, so they must be actual
// classes with usable prototypes, not arrow-function noops.
class _StubComponent {
  constructor(..._args: unknown[]) {}
  render(): null { return null; }
}

export const Text = _StubComponent;
export const Box = _StubComponent;
export const Container = _StubComponent;
export const Spacer = _StubComponent;
export const TruncatedText = _StubComponent;
export const TUI = _StubComponent;
export const Editor = _StubComponent;
export const Input = _StubComponent;
export const Loader = _StubComponent;
export const CancellableLoader = _StubComponent;
export const Image = _StubComponent;
export const Markdown = _StubComponent;
export const SelectList = _StubComponent;
export const SettingsList = _StubComponent;

// Autocomplete
export const CombinedAutocompleteProvider = noop;

// Keybindings
export const getKeybindings = () => ({});
export const setKeybindings = noop;
export const KeybindingsManager = _StubComponent;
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
export const ProcessTerminal = _StubComponent;
export const StdinBuffer = _StubComponent;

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
// Column-range slicing (ANSI/wide-char aware in the real pi-tui) — plain
// passthrough is fine here since these are used only by TUI-only components
// (e.g. tree-selector.js) that PiDroid never renders.
export const sliceByColumn = (line: string, _startCol: number, _length: number, _strict?: boolean) => line;
export const sliceWithWidth = (line: string, _startCol: number, _length: number, _strict?: boolean) => ({
  text: line,
  width: line.length,
});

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
  sliceByColumn, sliceWithWidth,
  CURSOR_MARKER, isFocusable,
};
