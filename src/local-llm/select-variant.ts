import { isPinned, isVariantPinned, type LocalModelEntry, type LocalModelVariant } from "./catalog";

export interface DeviceSoc {
  socManufacturer: string | null;
  socModel: string | null;
  hardware: string | null;
  board: string | null;
}
export interface ResolvedArtifact {
  url: string; fileName: string; sizeBytes: number; sha256: string; soc: "portable" | string;
}

type Vendor = LocalModelVariant["vendor"];

/** Map Android Build SoC fields to a vendor family, or null if unknown. */
function deviceVendor(soc: DeviceSoc): Vendor | null {
  const hay = [soc.socManufacturer, soc.socModel, soc.hardware, soc.board].filter(Boolean).join(" ").toLowerCase();
  if (/\bgoogle\b|\btensor\b/.test(hay)) return "google";
  if (/\bqualcomm\b|\bqti\b|\bsnapdragon\b|\bsm\d{4,}\b|\bqcs\d+\b/.test(hay)) return "qualcomm";
  if (/\bmediatek\b|\bmt\d{3,}\b/.test(hay)) return "mediatek";
  if (/\bintel\b/.test(hay)) return "intel";
  return null;
}

function portable(entry: LocalModelEntry): ResolvedArtifact | null {
  if (!isPinned(entry)) return null;
  return { url: entry.url, fileName: entry.fileName, sizeBytes: entry.sizeBytes, sha256: entry.sha256, soc: "portable" };
}

export function selectArtifact(
  entry: LocalModelEntry,
  deviceSoc: DeviceSoc | null,
  preferHardware: boolean,
): ResolvedArtifact | null {
  if (!preferHardware || !deviceSoc) return portable(entry);
  const vendor = deviceVendor(deviceSoc);
  if (!vendor) return portable(entry);
  const candidates = (entry.variants ?? []).filter((v) => v.vendor === vendor && isVariantPinned(v));
  if (candidates.length === 0) return portable(entry);
  let chosen: (LocalModelVariant & { url: string; fileName: string; sizeBytes: number; sha256: string }) | undefined;
  if (candidates.length === 1) {
    // Deliberate: a vendor with a single pinned variant is assumed to cover the
    // whole vendor family — we use it WITHOUT an SoC-token check. This can pick a
    // same-vendor SKU that doesn't match the exact device (e.g. the sole MediaTek
    // variant on a non-matching MediaTek SoC); we never pick a WRONG VENDOR. If
    // that build fails to load there is no automatic runtime fallback to portable
    // yet (the user must toggle the setting off). The multi-SKU disambiguation
    // guard below intentionally applies only when a vendor ships ≥2 variants.
    chosen = candidates[0] as typeof chosen;
  } else {
    // Multi-SKU vendor: match the SoC code token against socModel/hardware.
    const model = [deviceSoc.socModel, deviceSoc.hardware, deviceSoc.board].filter(Boolean).join(" ").toLowerCase().replace(/[\s_-]/g, "");
    chosen = candidates.find((v) => {
      const code = v.soc.split("-").slice(1).join(""); // e.g. "qualcomm-sm8750" -> "sm8750"
      return code.length > 0 && model.includes(code);
    }) as typeof chosen;
  }
  if (!chosen) return portable(entry); // no confident SKU match
  return { url: chosen.url, fileName: chosen.fileName, sizeBytes: chosen.sizeBytes, sha256: chosen.sha256, soc: chosen.soc };
}
