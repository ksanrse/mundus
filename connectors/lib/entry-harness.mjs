// Test-side harness for in-node connector entries. Loads an entry.js into a
// node:vm context (script semantics, like the QuickJS VM's ctx.eval in
// runtime/crates/mundus-connectors/src/vm.rs) with a permission-enforcing
// mock of the mundus SDK global, and invokes main exactly the way
// run_connector does: JSON.stringify(main(__input)).
//
// The mock mirrors dispatch_sdk_call (sdk.rs): SDK allowlist, manifest
// permissions, the stable refusal message, JSON in/out. The store holds
// written objects JSON-normalized so cross-realm prototypes cannot leak
// into assertions.

import { readFileSync } from "node:fs";
import vm from "node:vm";

export const SDK_OPERATIONS = ["objects.list", "objects.upsert", "kv.get", "time.running"];

export function loadEntry(entryPath, mundus) {
  const source = readFileSync(entryPath, "utf8");
  const context = vm.createContext({ mundus });
  vm.runInContext(source, context, { filename: entryPath });
  return { source, context };
}

export function runMain(context, input) {
  context.__input = input;
  try {
    return JSON.parse(vm.runInContext("JSON.stringify(main(__input))", context));
  } finally {
    delete context.__input;
  }
}

export function makeStore() {
  return new Map();
}

export function makeMockMundus({ store, permissions, connectorId, calls = [] }) {
  const allow = (op) => {
    if (!SDK_OPERATIONS.includes(op)) {
      throw new Error(`operation "${op}" is not in the connector SDK allowlist`);
    }
    if (!permissions.includes(op)) {
      throw new Error(`connector "${connectorId}" has not declared permission "${op}"`);
    }
  };
  const normalize = (value) => JSON.parse(JSON.stringify(value === undefined ? null : value));
  return {
    calls,
    mundus: {
      objects: {
        list: (params) => {
          allow("objects.list");
          calls.push({ op: "objects.list", params: normalize(params) });
          const ids = new Set((params && params.ids) || []);
          return [...store.values()].filter((object) => ids.has(object.id)).map(normalize);
        },
        upsert: (params) => {
          allow("objects.upsert");
          calls.push({ op: "objects.upsert", params: normalize(params) });
          const object = params && params.object;
          validateWriteObject(object);
          store.set(object.id, normalize(object));
          return true;
        },
      },
      kv: {
        get: (key) => {
          allow("kv.get");
          calls.push({ op: "kv.get", params: { key } });
          return null;
        },
      },
      time: {
        running: (params) => {
          allow("time.running");
          calls.push({ op: "time.running", params: normalize(params) });
          return [];
        },
      },
    },
  };
}

// Mirror of the host's shape validation before dispatch (the runtime worker
// owns the real one): the write must look like a MundusCoreObjectWrite.
export function validateWriteObject(object) {
  if (!object || typeof object !== "object") throw new Error("host: object is not an object");
  for (const field of ["id", "typeId", "title", "createdAt", "updatedAt"]) {
    if (typeof object[field] !== "string" || object[field] === "") {
      throw new Error(`host: object.${field} must be a non-empty string`);
    }
  }
  if (!object.propsJson || typeof object.propsJson !== "object") {
    throw new Error("host: propsJson must be an object");
  }
  if (!object.contentJson || typeof object.contentJson !== "object") {
    throw new Error("host: contentJson must be an object");
  }
}

// The SDK operations the entry source actually calls.
export function calledSdkOps(source) {
  const ops = [];
  for (const op of SDK_OPERATIONS) {
    const [namespace, name] = op.split(".");
    if (source.includes(`mundus.${namespace}.${name}(`)) ops.push(op);
  }
  return ops.sort();
}

const NODE_API_PATTERNS = [
  /\brequire\s*\(/,
  /\bprocess\s*\./,
  /\bBun\b/,
  /\bfetch\s*\(/,
  /^\s*import\s/m,
  /^\s*export\s/m,
  /__dirname/,
  /\bnode:/,
  /\bTextEncoder\b/,
  /\bBuffer\b/,
];

// Node-API lint for entry sources: the VM has none of these. Comments are
// stripped first — the lint guards code, not prose (entry headers name the
// very APIs they disclaim). Limitation: "//" inside a string literal would
// be stripped too; the entries carry no such strings.
function stripComments(source) {
  return source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/[^\n]*/g, "");
}

export function findNodeApis(source) {
  const code = stripComments(source);
  return NODE_API_PATTERNS.filter((pattern) => pattern.test(code)).map(String);
}
