// The parts of pako 1.x's entry file that src/node-shims/pako.ts builds on.
declare module "pako/index.js" {
  class Inflate {
    constructor(options?: object);
    push(data: Uint8Array | ArrayBuffer, mode?: boolean | number): boolean;
    onData(chunk: Uint8Array): void;
    err: number;
    msg: string;
    result: Uint8Array;
  }
  const pako: { Inflate: typeof Inflate };
  export default pako;
}
