import {
  PIDROID_CATALOG_ID,
  type A2uiWireMessage,
  type ComponentNode,
} from "../../ui/a2ui/protocol";
import {
  createSurfaceMsg,
  updateComponentsMsg,
  updateDataModelMsg,
  deleteSurfaceMsg,
} from "../../ui/a2ui/wire";
import { flatten, type TreeNode } from "./tree";

export type EmitSink = (message: A2uiWireMessage) => void;

export class Surface {
  private components: ComponentNode[] = [];
  private data: Record<string, unknown> = {};

  constructor(
    readonly surfaceId: string,
    private readonly emit: EmitSink,
  ) {}

  create(
    rootBuilder: TreeNode,
    initialData: Record<string, unknown>,
    options?: { autoCommit?: boolean; sendDataModel?: boolean },
  ): void {
    this.components = flatten(rootBuilder);
    this.data = { ...initialData };
    const wantsDataModel = options?.autoCommit === true || options?.sendDataModel === true;
    this.emit(
      createSurfaceMsg(
        this.surfaceId,
        PIDROID_CATALOG_ID,
        wantsDataModel ? { sendDataModel: true } : undefined,
      ),
    );
    this.emit(updateComponentsMsg(this.surfaceId, this.components));
    for (const [path, value] of Object.entries(this.data)) {
      this.emit(updateDataModelMsg(this.surfaceId, path, value));
    }
  }

  setData(path: string, value: unknown): void {
    this.data[path] = value;
    this.emit(updateDataModelMsg(this.surfaceId, path, value));
  }

  setComponents(rootBuilder: TreeNode): void {
    this.components = flatten(rootBuilder);
    this.emit(updateComponentsMsg(this.surfaceId, this.components));
  }

  delete(): void {
    this.emit(deleteSurfaceMsg(this.surfaceId));
  }

  snapshot(): Record<string, unknown> {
    return this.data;
  }
}
