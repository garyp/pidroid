export const unavailable = (mod: string) => (): never => {
  throw new Error(`node:${mod} unavailable in PiDroid`);
};
