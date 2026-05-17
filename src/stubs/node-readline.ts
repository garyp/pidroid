const notAvailable = (name: string) => (): never => {
  throw new Error(`readline.${name} is not available in the browser`);
};

export const createInterface = notAvailable("createInterface");

export default { createInterface };
