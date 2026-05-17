const notAvailable = (name: string) => (): never => {
  throw new Error(`node:stream.${name} is not available in the browser`);
};

export class Readable {
  static from = notAvailable("Readable.from");
  pipe = notAvailable("Readable#pipe");
  read = notAvailable("Readable#read");
}

export class Writable {
  write = notAvailable("Writable#write");
  end = notAvailable("Writable#end");
}

export class Transform extends Readable {}

export const pipeline = notAvailable("pipeline");

export default { Readable, Writable, Transform, pipeline };
