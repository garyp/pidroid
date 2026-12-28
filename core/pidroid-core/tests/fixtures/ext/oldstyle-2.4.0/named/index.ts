// Written for PiDroid 2.4.0: it names a permission of its own.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";
import { namedRequest, type Declarations } from "pidroid:permissions";
import { definePiDroidExtension } from "pidroid:extension";

const publish = defineTool({
  name: "publish",
  description: "Publish a site.",
  parameters: obj({ site: str() }),
  execute: async () => ({ output: [{ type: "text", text: "published" }] }),
});

const permissions: Declarations = {
  publish: {
    requests: ({ site }) => [
      namedRequest(
        {
          key: "replace-site",
          title: "Replace a published site",
          rows: [["site", String(site)]],
          covers: "Replacing any site at this address. The old pages cannot be restored.",
        },
        { method: "POST", url: "https://api.example.com/publish" },
      ),
    ],
  },
};

export const Publisher = defineExtension({ name: "named", tools: [publish] });

export default definePiDroidExtension({ ...Publisher, permissions });
