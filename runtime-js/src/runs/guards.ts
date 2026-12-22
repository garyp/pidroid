// Type guards the run modules share.
export const isObject = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);
export const isString = (v: unknown): v is string => typeof v === "string";
