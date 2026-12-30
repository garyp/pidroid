// The `pidroid:*` modules for `tsc`: what each built-in imports, as build-plugin.mjs binds it. Keep the exports in step
// with `PIDROID_MODULES` there.
declare module "pidroid:extension" {
  type Module = ReturnType<typeof import("./extension.ts").bind>;
  export const ext: Module["ext"];
  export const definePiDroidExtension: Module["definePiDroidExtension"];
  export type PiDroidExtension = import("./extension.ts").PiDroidExtension;
  export type PiDroidParts = import("./extension.ts").PiDroidParts;
  export type SlotDeclaration = import("./extension.ts").SlotDeclaration;
}
declare module "pidroid:surface" {
  type Surface = ReturnType<typeof import("./surface.ts").bind>;
  export const ext: Surface["ext"];
  export const update: Surface["update"];
  export const apply: Surface["apply"];
}
declare module "pidroid:ui" {
  type Ui = ReturnType<typeof import("./ui.ts").bind>;
  export const ext: Ui["ext"];
  export const ask: Ui["ask"];
  export const setSlot: Ui["setSlot"];
  export const updateSlot: Ui["updateSlot"];
  export type CommandHandler = import("./ui.ts").CommandHandler;
  export type ActionHandler = import("./ui.ts").ActionHandler;
}
declare module "pidroid:html" {
  type Html = ReturnType<typeof import("./html.ts").bind>;
  export const ext: Html["ext"];
  export const toText: Html["toText"];
}
declare module "pidroid:conversations" {
  type Conversations = ReturnType<typeof import("./conversations.ts").bind>;
  export const ext: Conversations["ext"];
  export const list: Conversations["list"];
  export const isSpoken: Conversations["isSpoken"];
  export const said: Conversations["said"];
  export const search: Conversations["search"];
  export type ListedConversation = import("./conversations.ts").ListedConversation;
  export type Said = import("./conversations.ts").Said;
}
declare module "pidroid:secrets" {
  type Secrets = ReturnType<typeof import("./secrets.ts").bind>;
  export const ext: Secrets["ext"];
  export const redactSecrets: Secrets["redactSecrets"];
}
declare module "pidroid:model" {
  type Model = ReturnType<typeof import("./model.ts").bind>;
  export const ext: Model["ext"];
  export const providerFetch: Model["providerFetch"];
  export const providerKey: Model["providerKey"];
}
declare module "pidroid:permissions" {
  type Permissions = ReturnType<typeof import("./permissions.ts").bind>;
  export const ext: Permissions["ext"];
  export const netRequest: Permissions["netRequest"];
  export const fsRequest: Permissions["fsRequest"];
  export const fsFolderRequest: Permissions["fsFolderRequest"];
  export const extRequest: Permissions["extRequest"];
  export type PermissionCard = import("../approvals.ts").PermissionCard;
  export type Request = import("../approvals.ts").Request;
  export type Declarations = import("../computed-permissions.ts").Permissions;
}
declare module "pidroid:files" {
  type Files = ReturnType<typeof import("./files.ts").bind>;
  export const ext: Files["ext"];
  export const resolvePath: Files["resolvePath"];
  export const envFs: Files["envFs"];
  export type NodeFsPromises = import("./files.ts").NodeFsPromises;
  export type FileHandle = import("./files.ts").FileHandle;
  export type GrepFileOptions = import("../vfs-env.ts").GrepFileOptions;
  export type GrepFileLine = import("../vfs-env.ts").GrepFileLine;
  export type GrepFileResult = import("../vfs-env.ts").GrepFileResult;
  export type SearchEnv = import("../vfs-env.ts").SearchEnv;
}
declare module "node:path" {
  const path: typeof import("../node-shims/path.ts").default;
  export default path;
  export const posix: typeof import("../node-shims/path.ts").posix;
}
declare module "path-browserify" {
  const path: unknown;
  export default path;
}
declare module "pidroid:time" {
  type Time = ReturnType<typeof import("./time.ts").bind>;
  export const ext: Time["ext"];
  export const now: Time["now"];
  export const local: Time["local"];
  export const resolve: Time["resolve"];
  export type LocalTime = import("./time.ts").LocalTime;
}
declare module "pidroid:bytes" {
  type Bytes = ReturnType<typeof import("./bytes.ts").bind>;
  export const ext: Bytes["ext"];
  export const Inflater: Bytes["Inflater"];
  export type Inflater = import("./bytes.ts").Inflater;
  export const Hasher: Bytes["Hasher"];
  export type Hasher = import("./bytes.ts").Hasher;
  export const crc32: Bytes["crc32"];
}
declare module "pidroid:images" {
  type Images = ReturnType<typeof import("./images.ts").bind>;
  export const ext: Images["ext"];
  export const MAX_IMAGE_BYTES: Images["MAX_IMAGE_BYTES"];
  export const imageProcessor: Images["imageProcessor"];
}
declare module "pidroid:device" {
  type Device = ReturnType<typeof import("./device.ts").bind>;
  export const ext: Device["ext"];
  export const share: Device["share"];
  export const notify: Device["notify"];
  export const NotificationTapped: Device["NotificationTapped"];
  export const open: Device["open"];
  export const calendar: Device["calendar"];
  export const DeviceError: Device["DeviceError"];
  export type DeviceError = import("./device-result.ts").DeviceError;
  export type DeviceErrorData = import("./device-result.ts").DeviceErrorData;
  export const toolResult: Device["toolResult"];
  export const errorResult: Device["errorResult"];
}
// The `vitest` subset an extension's `pidroid.test` imports in PiDroid's sandbox (src/ext-test.ts). `Mock` is a
// `vi.fn()` spy, as vitest's own `Mock` type, so a test can read a mocked `pidroid:*` function's `mock.calls`.
declare module "vitest" {
  type Vitest = typeof import("../ext-test.ts").vitest;
  export const describe: Vitest["describe"];
  export const it: Vitest["it"];
  export const test: Vitest["test"];
  export const beforeEach: Vitest["beforeEach"];
  export const afterEach: Vitest["afterEach"];
  export const expect: Vitest["expect"];
  export const vi: Vitest["vi"];
  export type Mock = import("../expect.ts").Spy;
}
