import { describe, it, expect } from "vitest";
import { Blob, File } from "../src/agent/js-engine/guest/blob";
import {
  boundaryFromContentType,
  FormData,
  formDataContentType,
  formDataToBytes,
  parseMultipart,
  parseUrlencoded,
} from "../src/agent/js-engine/guest/formdata";
import { utf8Encode } from "../src/agent/js-engine/guest/codecs";

describe("fetch-guest FormData core API", () => {
  it("append() accumulates multiple entries for the same name; get() returns the first", () => {
    const fd = new FormData();
    fd.append("a", "1");
    fd.append("a", "2");
    expect(fd.get("a")).toBe("1");
    expect(fd.getAll("a")).toEqual(["1", "2"]);
  });

  it("set() replaces all existing entries for a name with a single one, preserving position", () => {
    const fd = new FormData();
    fd.append("a", "1");
    fd.append("b", "x");
    fd.append("a", "2");
    fd.set("a", "new");
    expect(fd.getAll("a")).toEqual(["new"]);
    expect(Array.from(fd.keys())).toEqual(["a", "b"]); // "a" kept its original first slot
  });

  it("set() on a not-yet-present name appends", () => {
    const fd = new FormData();
    fd.set("a", "1");
    expect(fd.getAll("a")).toEqual(["1"]);
  });

  it("has()/delete()", () => {
    const fd = new FormData();
    fd.append("a", "1");
    expect(fd.has("a")).toBe(true);
    expect(fd.has("b")).toBe(false);
    fd.delete("a");
    expect(fd.has("a")).toBe(false);
  });

  it("forEach and iteration (entries/keys/values/Symbol.iterator) preserve append order", () => {
    const fd = new FormData();
    fd.append("a", "1");
    fd.append("b", "2");
    fd.append("a", "3");

    const seen: Array<[string, unknown]> = [];
    fd.forEach((v, k) => seen.push([k, v]));
    expect(seen).toEqual([
      ["a", "1"],
      ["b", "2"],
      ["a", "3"],
    ]);

    expect(Array.from(fd.keys())).toEqual(["a", "b", "a"]);
    expect(Array.from(fd.values())).toEqual(["1", "2", "3"]);
    expect(Array.from(fd.entries())).toEqual([
      ["a", "1"],
      ["b", "2"],
      ["a", "3"],
    ]);
    expect(Array.from(fd)).toEqual(Array.from(fd.entries()));
  });

  it("a Blob value round-trips through get()/getAll()", () => {
    const fd = new FormData();
    const blob = new Blob(["hi"], { type: "text/plain" });
    fd.append("file", blob, "hi.txt");
    expect(fd.get("file")).toBe(blob);
  });

  // entries()/keys()/values() iterator prototype shape, mirroring
  // guest/headers.ts's %IteratorPrototype%-derived approach (see that file's
  // header comment / the WPT headers-basic.any.js checkIteratorProperties
  // check it was built to satisfy). A plain generator's returned object has
  // an extra GeneratorPrototype hop that a native iterable<> IDL binding
  // does not have.
  it("entries()/keys()/values() iterators are one hop from %IteratorPrototype%, matching headers.ts's shape", () => {
    const fd = new FormData();
    fd.append("a", "1");
    const iteratorPrototype = Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()));
    for (const it of [fd.entries(), fd.keys(), fd.values(), fd[Symbol.iterator]()]) {
      const proto = Object.getPrototypeOf(it);
      expect(Object.getPrototypeOf(proto)).toBe(iteratorPrototype);
      const desc = Object.getOwnPropertyDescriptor(proto, "next");
      expect(desc?.configurable).toBe(true);
      expect(desc?.enumerable).toBe(true);
      expect(desc?.writable).toBe(true);
    }
  });
});

describe("fetch-guest FormData multipart serialization", () => {
  it("produces a Content-Type with a boundary, matching what formDataToBytes actually used", () => {
    const fd = new FormData();
    fd.append("name", "value");
    const contentType = formDataContentType(fd);
    const m = /boundary=(\S+)/.exec(contentType);
    expect(m).not.toBeNull();
    const boundary = m![1];

    const bytes = formDataToBytes(fd);
    const text = new TextDecoder().decode(bytes);
    expect(text).toContain("--" + boundary + "\r\n");
    expect(text).toContain("--" + boundary + "--\r\n");
  });

  it("computing the Content-Type again after formDataToBytes still agrees (boundary is memoized)", () => {
    const fd = new FormData();
    fd.append("a", "1");
    const bytes = formDataToBytes(fd); // serialize FIRST this time
    const ct = formDataContentType(fd); // then ask for the header
    const boundary = /boundary=(\S+)/.exec(ct)![1];
    expect(new TextDecoder().decode(bytes)).toContain("--" + boundary + "\r\n");
  });

  it("serializes a string field with correct Content-Disposition framing", () => {
    const fd = new FormData();
    fd.append("name", "value");
    const text = new TextDecoder().decode(formDataToBytes(fd));
    const boundary = /boundary=(\S+)/.exec(formDataContentType(fd))![1];
    expect(text).toBe(
      "--" +
        boundary +
        "\r\n" +
        'Content-Disposition: form-data; name="name"\r\n\r\n' +
        "value\r\n" +
        "--" +
        boundary +
        "--\r\n",
    );
  });

  it("serializes a File field with filename and Content-Type per part", () => {
    const fd = new FormData();
    const file = new File(["abc"], "hi.txt", { type: "text/plain" });
    fd.append("upload", file);
    const boundary = /boundary=(\S+)/.exec(formDataContentType(fd))![1];
    const text = new TextDecoder().decode(formDataToBytes(fd));
    expect(text).toBe(
      "--" +
        boundary +
        "\r\n" +
        'Content-Disposition: form-data; name="upload"; filename="hi.txt"\r\n' +
        "Content-Type: text/plain\r\n" +
        "\r\n" +
        "abc\r\n" +
        "--" +
        boundary +
        "--\r\n",
    );
  });

  it("a Blob (not File) value defaults filename to 'blob'", () => {
    const fd = new FormData();
    fd.append("upload", new Blob(["xyz"]));
    const text = new TextDecoder().decode(formDataToBytes(fd));
    expect(text).toContain('filename="blob"');
  });

  it("an explicit filename argument overrides a File's own name", () => {
    const fd = new FormData();
    fd.append("upload", new File(["xyz"], "original.txt"), "renamed.txt");
    const text = new TextDecoder().decode(formDataToBytes(fd));
    expect(text).toContain('filename="renamed.txt"');
    expect(text).not.toContain("original.txt");
  });

  it("a Blob part omits the Content-Type line when its type is empty", () => {
    const fd = new FormData();
    fd.append("upload", new Blob(["xyz"])); // no type
    const text = new TextDecoder().decode(formDataToBytes(fd));
    expect(text).not.toContain("Content-Type: \r\n");
  });

  it("multiple fields serialize in append order, each as its own part", () => {
    const fd = new FormData();
    fd.append("a", "1");
    fd.append("b", "2");
    const boundary = /boundary=(\S+)/.exec(formDataContentType(fd))![1];
    const text = new TextDecoder().decode(formDataToBytes(fd));
    const aIdx = text.indexOf('name="a"');
    const bIdx = text.indexOf('name="b"');
    expect(aIdx).toBeGreaterThan(-1);
    expect(bIdx).toBeGreaterThan(aIdx);
    expect(text.match(new RegExp("--" + boundary.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "\\b", "g"))?.length).toBe(
      3, // two field boundaries + the closing boundary
    );
  });

  it("escapes a double-quote in a field name", () => {
    const fd = new FormData();
    fd.append('weird"name', "v");
    const text = new TextDecoder().decode(formDataToBytes(fd));
    expect(text).toContain('name="weird%22name"');
  });

  it("an empty FormData serializes as just the closing boundary line", () => {
    const fd = new FormData();
    const boundary = /boundary=(\S+)/.exec(formDataContentType(fd))![1];
    const text = new TextDecoder().decode(formDataToBytes(fd));
    expect(text).toBe("--" + boundary + "--\r\n");
  });

  it("escapes CR/LF in a field name to %0D%0A so it can't inject a spurious header/boundary line", () => {
    const fd = new FormData();
    fd.append("evil\r\nX-Injected: 1", "v");
    const text = new TextDecoder().decode(formDataToBytes(fd));
    const m = /name="([^"]*)"/.exec(text);
    expect(m).not.toBeNull();
    const escapedName = m![1];
    expect(escapedName).toBe("evil%0D%0AX-Injected: 1");
    // No raw CR/LF must have survived into the serialized header line.
    expect(escapedName).not.toMatch(/[\r\n]/);
  });

  it("escapes CR/LF in a filename the same way", () => {
    const fd = new FormData();
    fd.append("upload", new Blob(["x"]), "evil\r\nX-Injected: 1.txt");
    const text = new TextDecoder().decode(formDataToBytes(fd));
    const m = /filename="([^"]*)"/.exec(text);
    expect(m).not.toBeNull();
    expect(m![1]).toBe("evil%0D%0AX-Injected: 1.txt");
    expect(m![1]).not.toMatch(/[\r\n]/);
  });
});

describe("fetch-guest FormData parsing (Body.formData() consume path)", () => {
  it("boundaryFromContentType handles bare and quoted boundaries", () => {
    expect(boundaryFromContentType("multipart/form-data; boundary=abc")).toBe("abc");
    expect(boundaryFromContentType('multipart/form-data; boundary="a b;c"')).toBe("a b;c");
    expect(boundaryFromContentType("multipart/form-data")).toBeNull();
  });

  it("parseUrlencoded: empty input -> empty FormData", () => {
    expect(Array.from(parseUrlencoded("").entries())).toEqual([]);
  });

  it("parseUrlencoded: decodes pairs, '+' as space, and percent escapes", () => {
    const fd = parseUrlencoded("a=1&b=two+words&c%20d=e%26f&flag");
    expect(fd.get("a")).toBe("1");
    expect(fd.get("b")).toBe("two words");
    expect(fd.get("c d")).toBe("e&f");
    expect(fd.get("flag")).toBe("");
  });

  it("parseMultipart: throws TypeError on empty/boundary-less bytes", () => {
    expect(() => parseMultipart(new Uint8Array(0), "boundary")).toThrow(TypeError);
    expect(() => parseMultipart(utf8Encode("no boundary here"), "boundary")).toThrow(TypeError);
  });

  it("parseMultipart: round-trips a FormData serialized by formDataToBytes", async () => {
    const fd = new FormData();
    fd.append("name", "value");
    fd.append("other", "second");
    fd.append("upload", new File(["file body"], "f.txt"), "f.txt");
    const boundary = formDataContentType(fd).split("boundary=")[1];
    const parsed = parseMultipart(formDataToBytes(fd), boundary);
    expect(parsed.get("name")).toBe("value");
    expect(parsed.get("other")).toBe("second");
    const file = parsed.get("upload");
    expect(file).toBeInstanceOf(File);
    expect(await (file as File).text()).toBe("file body");
    expect((file as File).name).toBe("f.txt");
  });
});
