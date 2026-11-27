// The `pidroid:*` modules for `tsc`: what each built-in imports, as build-plugin.mjs binds it. Keep the exports in step
// with `PIDROID_MODULES` there.
declare module "pidroid:db" {
  type Db = ReturnType<typeof import("./db.ts").bind>;
  export const ext: Db["ext"];
  export const open: Db["open"];
}
declare module "pidroid:model" {
  type Model = ReturnType<typeof import("./model.ts").bind>;
  export const ext: Model["ext"];
  export const complete: Model["complete"];
}
declare module "pidroid:surface" {
  type Surface = ReturnType<typeof import("./surface.ts").bind>;
  export const ext: Surface["ext"];
  export const update: Surface["update"];
}
