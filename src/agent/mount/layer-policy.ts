// src/agent/mount/layer-policy.ts
//
// Per-layer dispatch policy. Each layer (1, 2, 3) carries an allowlist of
// driver kinds it's willing to dispatch to. Drivers don't know about layers;
// the policy lives entirely on the layer side.

export class LayerDispatchPolicy {
  public readonly allowedKinds: ReadonlySet<string>;

  constructor(
    public readonly layerName: string,
    kinds: readonly string[],
  ) {
    this.allowedKinds = new Set(kinds);
  }

  static fromList(layerName: string, kinds: readonly string[]): LayerDispatchPolicy {
    return new LayerDispatchPolicy(layerName, kinds);
  }

  /** v1 layer-2 (agent read-tool) policy. Excludes js:opfs (see spec § 7.4). */
  static layer2V1(): LayerDispatchPolicy {
    return LayerDispatchPolicy.fromList("agent read-tool", [
      "sandbox", "bundled_resources", "js:memfs",
    ]);
  }

  /** v1 layer-3 (WASI / bash subshell) policy. Same OPFS exclusion as layer 2. */
  static layer3V1(): LayerDispatchPolicy {
    return LayerDispatchPolicy.fromList("wasi", [
      "sandbox", "bundled_resources", "js:memfs",
    ]);
  }

  allows(driverKind: string): boolean {
    return this.allowedKinds.has(driverKind);
  }
}
