const notAvailable = (name: string) => (): never => {
  throw new Error(`node:module.${name} is not available in the browser`);
};

export const createRequire = notAvailable("createRequire");

export default { createRequire };
