export interface NeedsApproval {
  token: string;
  action: string;
  target: string;
}

const PREFIX = "NeedsApproval:";

export function parseNeedsApproval(message: string): NeedsApproval | null {
  const start = message.indexOf(PREFIX);
  if (start === -1) return null;
  const rest = message.slice(start + PREFIX.length);
  // Format: <token>:<action>:<target...>. Token and action contain no colons;
  // target may contain colons (e.g. on Windows-style paths) so consume the
  // remainder verbatim.
  const firstColon = rest.indexOf(":");
  if (firstColon === -1) return null;
  const token = rest.slice(0, firstColon);
  const afterToken = rest.slice(firstColon + 1);
  const secondColon = afterToken.indexOf(":");
  if (secondColon === -1) return null;
  const action = afterToken.slice(0, secondColon);
  const target = afterToken.slice(secondColon + 1);
  if (!token || !action || !target) return null;
  return { token, action, target };
}
