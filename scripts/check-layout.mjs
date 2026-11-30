import { access } from "node:fs/promises";

// The checkout is the Engine and Manager Cargo workspaces plus one command
// surface: the root justfile is the only entry point, and a missing file means
// this is not a full Mundus tree.
const required = ["justfile", "runtime/Cargo.toml", "manager/Cargo.toml"];

for (const file of required) await access(file);
console.log(`shell layout ok (${required.length} ownership manifests)`);
