// picomatch 4.0.7 ships no types. Its `posix.js` entry is `lib/picomatch.js` with POSIX paths fixed: no platform
// detection (README "API"). Only the call this built-in makes is declared.
declare module "picomatch/posix.js" {
  type Options = { dot?: boolean; matchBase?: boolean };
  function picomatch(glob: string, options?: Options): (path: string) => boolean;
  export default picomatch;
}
