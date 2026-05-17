export function fileURLToPath(url: string | URL): string {
  const u = typeof url === "string" ? new URL(url) : url;
  return u.pathname;
}

export function pathToFileURL(path: string): URL {
  return new URL("file://" + path);
}

export default { fileURLToPath, pathToFileURL };
