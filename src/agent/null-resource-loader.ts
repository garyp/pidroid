/**
 * NullResourceLoader — Phase 4a placeholder.
 *
 * Returns empty / no-op results for every ResourceLoader method so that
 * AgentSessionRuntime can start without reading skills, prompts, themes, or
 * extensions from disk. Phase 4b will replace this with a real loader that
 * reads bundled resources from OPFS.
 */

import type { ResourceLoader, LoadExtensionsResult } from "@earendil-works/pi-coding-agent";
import { createExtensionRuntime } from "@earendil-works/pi-coding-agent";

// ResourceExtensionPaths is not re-exported from the main package entry.
// Extract it from the ResourceLoader interface directly.
type ResourceExtensionPaths = Parameters<ResourceLoader["extendResources"]>[0];

export class NullResourceLoader implements ResourceLoader {
  getExtensions(): LoadExtensionsResult {
    return {
      extensions: [],
      errors: [],
      runtime: createExtensionRuntime(),
    };
  }

  getSkills(): { skills: []; diagnostics: [] } {
    return { skills: [], diagnostics: [] };
  }

  getPrompts(): { prompts: []; diagnostics: [] } {
    return { prompts: [], diagnostics: [] };
  }

  getThemes(): { themes: []; diagnostics: [] } {
    return { themes: [], diagnostics: [] };
  }

  getAgentsFiles(): { agentsFiles: [] } {
    return { agentsFiles: [] };
  }

  getSystemPrompt(): undefined {
    return undefined;
  }

  getAppendSystemPrompt(): string[] {
    return [];
  }

  // eslint-disable-next-line @typescript-eslint/no-unused-vars
  extendResources(_paths: ResourceExtensionPaths): void {
    // No-op: NullResourceLoader has no resources to extend.
  }

  async reload(): Promise<void> {
    // No-op: nothing to reload.
  }
}
