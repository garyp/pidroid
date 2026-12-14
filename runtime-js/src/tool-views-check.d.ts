/** The problems of `views`' components against `catalog`, one text each (see tool-views-check.js). */
export function toolViewProblems(
  views: Record<string, Record<string, unknown>> | undefined,
  catalog: { id: string },
  validatePayload: (catalogs: unknown[], messages: unknown[]) => unknown,
): string[];
