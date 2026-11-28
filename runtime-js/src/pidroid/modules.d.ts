// The `pidroid:*` modules for `tsc`: what each built-in imports, as build-plugin.mjs binds it. Keep the exports in step
// with `PIDROID_MODULES` there.
declare module "pidroid:surface" {
  type Surface = ReturnType<typeof import("./surface.ts").bind>;
  export const ext: Surface["ext"];
  export const update: Surface["update"];
}
declare module "pidroid:device" {
  type Device = ReturnType<typeof import("./device.ts").bind>;
  export const ext: Device["ext"];
  export const share: Device["share"];
  export const notify: Device["notify"];
  export const open: Device["open"];
}
