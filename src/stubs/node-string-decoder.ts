export class StringDecoder {
  private _enc: string;
  constructor(encoding = "utf8") {
    this._enc = encoding;
  }
  write(buf: Buffer | Uint8Array): string {
    return new TextDecoder(this._enc).decode(buf);
  }
  end(buf?: Buffer | Uint8Array): string {
    return buf ? this.write(buf) : "";
  }
}

export default { StringDecoder };
