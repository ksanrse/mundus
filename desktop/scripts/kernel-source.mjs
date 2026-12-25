import path from "node:path";
import { fileURLToPath } from "node:url";

export const MUNDUS_CORE_SOURCE = "core/crates/kernel";
const repoRoot = fileURLToPath(new URL("../..", import.meta.url));
export const MUNDUS_CORE_SOURCE_DIR = path.join(repoRoot, MUNDUS_CORE_SOURCE);
