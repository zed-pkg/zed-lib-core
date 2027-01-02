import { realpathSync } from "node:fs";

/** Whether Node was started with this file. `import.meta.main` would be undefined, and so false, before Node 24.2. */
export const isMain = (file: string): boolean => process.argv[1] !== undefined && realpathSync(process.argv[1]) === file;
