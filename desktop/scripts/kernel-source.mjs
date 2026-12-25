import path from "node:path";
import { fileURLToPath } from "node:url";

export const DATACORE_SOURCE = "core/crates/kernel";
const repoRoot = fileURLToPath(new URL("../..", import.meta.url));
export const DATACORE_SOURCE_DIR = path.join(repoRoot, DATACORE_SOURCE);
