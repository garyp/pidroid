import { invoke } from "@tauri-apps/api/core";

export interface DirEntry {
  name: string;
  isFile: boolean;
  isDir: boolean;
  size: number;
}

export interface FileStats {
  isFile: boolean;
  isDir: boolean;
  size: number;
  modifiedMs: number | null;
}

export interface FileSystem {
  readFile(path: string): Promise<string>;
  writeFile(path: string, content: string): Promise<void>;
  mkdir(path: string): Promise<void>;
  readdir(path: string): Promise<DirEntry[]>;
  stat(path: string): Promise<FileStats>;
  remove(path: string): Promise<void>;
  exists(path: string): Promise<boolean>;
  realpath(path: string): Promise<string>;
}

export class ExecutionEnvAdapter {
  readonly fileSystem: FileSystem = {
    readFile: (path) => invoke("fs_read_file", { path }),

    writeFile: (path, content) => invoke("fs_write_file", { path, content }),

    mkdir: (path) => invoke("fs_mkdir", { path }),

    readdir: async (path) => {
      const raw: Array<{ name: string; is_file: boolean; is_dir: boolean; size: number }> =
        await invoke("fs_readdir", { path });
      return raw.map((e) => ({
        name: e.name,
        isFile: e.is_file,
        isDir: e.is_dir,
        size: e.size,
      }));
    },

    stat: async (path) => {
      const raw: { is_file: boolean; is_dir: boolean; size: number; modified_ms: number | null } =
        await invoke("fs_stat", { path });
      return {
        isFile: raw.is_file,
        isDir: raw.is_dir,
        size: raw.size,
        modifiedMs: raw.modified_ms,
      };
    },

    remove: (path) => invoke("fs_remove", { path }),

    exists: (path) => invoke("fs_exists", { path }),

    realpath: (path) => invoke("fs_realpath", { path }),
  };
}
