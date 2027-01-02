// Test-side harness for in-node connector entries. Loads an entry.js into a
// node:vm context (script semantics, like the QuickJS VM's ctx.eval in
// runtime/crates/mundus-connectors/src/vm.rs) with a permission-enforcing
// mock of the mundus SDK global, and invokes main exactly the way
// run_connector does: JSON.stringify(main(__input)).
//
// The mock mirrors dispatch_sdk_call (sdk.rs) and the validating write host
// (PR #392, runtime/crates/mundus-node/src/connector_writes.rs): the SDK
// allowlist, manifest permissions, the stable refusal message, JSON in/out,
// and — for mundus.objects.upsert({id, typeId, title?, props, content?}) —
// the host's own gate: the type allowlist (core.workout in this slice), the
// closed domain schema for props (driven by the real workout.json, mirroring
// domain::type::validation::validate_schema), and the write envelope the host
// owns (typeVersion, createdAt/updatedAt). The store holds what the kernel
// would hold, JSON-normalized so cross-realm prototypes cannot leak into
// assertions.

import { readFileSync } from "node:fs";
import path from "node:path";
import vm from "node:vm";

export const SDK_OPERATIONS = [
  "objects.list",
  "objects.upsert",
  "metrics.append",
  "metrics.query",
  "metrics.series",
  "metrics.catalog",
  "metrics.devices.list",
  "metrics.devices.upsert",
  "kv.get",
  "kv.set",
  "auth.info",
  "http.post",
  "time.running",
];

// The host's writable-type allowlist in this slice (connector_writes.rs).
export const WRITABLE_TYPE_ID = "core.workout";

const here = path.resolve(import.meta.dirname);
const workoutDefinition = JSON.parse(
  readFileSync(
    path.join(here, "../../core/crates/domain/src/type/definitions/workout.json"),
    "utf8",
  ),
);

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

export function makeMockMundus({
  store,
  permissions,
  connectorId,
  calls = [],
  kv = new Map(),
  types = new Map(),
  authInfo = { id: connectorId, connected: false },
  httpPost = null,
}) {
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
    kv,
    types,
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
          const stored = validateWriteParams(params);
          store.set(stored.id, normalize(stored));
          return true;
        },
      },
      types: {
        register: (params) => {
          allow("types.register");
          calls.push({ op: "types.register", params: normalize(params) });
          types.set(params.typeId, normalize(params));
          return { typeId: params.typeId, version: params.version };
        },
      },
      metrics: {
        append: (params) => {
          allow("metrics.append");
          calls.push({ op: "metrics.append", params: normalize(params) });
          const count = Array.isArray(params && params.samples) ? params.samples.length : 0;
          return { daysUpdated: count > 0 ? 1 : 0, samplesStored: count };
        },
        query: (params) => {
          allow("metrics.query");
          calls.push({ op: "metrics.query", params: normalize(params) });
          return { metric: params && params.metric, unit: "", samples: [] };
        },
        series: (params) => {
          allow("metrics.series");
          calls.push({ op: "metrics.series", params: normalize(params) });
          return [];
        },
        catalog: () => {
          allow("metrics.catalog");
          calls.push({ op: "metrics.catalog", params: {} });
          return { metrics: [], workoutActivities: [], deviceKinds: [] };
        },
        devices: {
          list: (params) => {
            allow("metrics.devices.list");
            calls.push({ op: "metrics.devices.list", params: normalize(params) });
            return [];
          },
          upsert: (params) => {
            allow("metrics.devices.upsert");
            calls.push({ op: "metrics.devices.upsert", params: normalize(params) });
            return normalize(params);
          },
        },
      },
      kv: {
        get: (key) => {
          allow("kv.get");
          calls.push({ op: "kv.get", params: { key } });
          return kv.has(key) ? kv.get(key) : null;
        },
        set: (key, value) => {
          allow("kv.set");
          calls.push({ op: "kv.set", params: { key, value } });
          kv.set(key, String(value));
          return true;
        },
      },
      auth: {
        info: () => {
          allow("auth.info");
          calls.push({ op: "auth.info", params: {} });
          return normalize(authInfo);
        },
      },
      http: {
        post: (params) => {
          allow("http.post");
          calls.push({ op: "http.post", params: normalize(params) });
          if (!httpPost) throw new Error("mock httpPost handler not provided");
          return normalize(httpPost(normalize(params)));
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

// --- the host's write gate, mirrored (PR #392 connector_writes.rs) ---

// Mirror of validated_workout_write: validate the connector-facing write and
// build the kernel envelope the host owns. Throws, like the host's Err,
// which the SDK surfaces to the entry as a JS exception.
export function validateWriteParams(params) {
  if (!params || typeof params !== "object" || Array.isArray(params)) {
    throw new Error("host: write params must be a JSON object");
  }
  const typeId = requiredStr(params, "typeId");
  if (typeId !== WRITABLE_TYPE_ID) {
    throw new Error(`host: connector writes are limited to "${WRITABLE_TYPE_ID}", got "${typeId}"`);
  }
  const id = requiredStr(params, "id");
  const props = params.props === undefined ? null : params.props;
  const content = params.content === undefined ? {} : params.content;
  validateWorkoutProps(props, content);
  const title =
    typeof params.title === "string" && params.title.trim() !== ""
      ? params.title
      : typeof props.activity === "string"
        ? props.activity
        : WRITABLE_TYPE_ID;
  const now = new Date().toISOString();
  return {
    id,
    typeId,
    typeVersion: workoutDefinition.version,
    title,
    contentJson: content,
    propsJson: props,
    createdAt: now,
    updatedAt: now,
    deletedAt: null,
  };
}

function requiredStr(object, field) {
  const value = object[field];
  if (typeof value !== "string" || value.trim() === "") {
    throw new Error(`host: write field "${field}" must be a non-empty string`);
  }
  return value;
}

function validateWorkoutProps(props, content) {
  // Mirror of validate_canonical for core.workout: props against the closed
  // schema in workout.json, content against the content contract
  // (application/json, shape object).
  validateSchema(workoutDefinition.schema, props, "");
  if (!content || typeof content !== "object" || Array.isArray(content)) {
    throw new Error("host: object props do not satisfy the core.workout schema: content shape");
  }
}

// Mirror of domain::type::validation::validate_schema (content.rs) for the
// keywords workout.json uses. `date-time` stays an annotation, exactly like
// the domain validator; `date` would be enforced. Throws on the first
// violation, naming the schema like the host's error does.
export function validateSchema(schema, value, pointer) {
  const fail = (keyword) => {
    throw new Error(
      `host: object props do not satisfy the core.workout schema: ${pointer} ${keyword}`,
    );
  };
  const types = Array.isArray(schema.type) ? schema.type : [schema.type];
  const matches = (name) => {
    switch (name) {
      case "object":
        return typeof value === "object" && value !== null && !Array.isArray(value);
      case "array":
        return Array.isArray(value);
      case "string":
        return typeof value === "string";
      case "number":
        return typeof value === "number";
      case "integer":
        return typeof value === "number" && Number.isInteger(value);
      case "boolean":
        return typeof value === "boolean";
      case "null":
        return value === null;
      default:
        return false;
    }
  };
  if (schema.type !== undefined) {
    if (!types.some(matches)) fail("type");
    if (value === null) return;
  }
  if (schema.format === "date" && typeof value === "string" && !/^\d{4}-\d{2}-\d{2}$/.test(value)) {
    fail("format");
  }
  if (Array.isArray(schema.enum) && !schema.enum.some((candidate) => candidate === value)) {
    fail("enum");
  }
  if (typeof schema.minimum === "number" && typeof value === "number" && value < schema.minimum) {
    fail("minimum");
  }
  if (typeof schema.maximum === "number" && typeof value === "number" && value > schema.maximum) {
    fail("maximum");
  }
  if (
    typeof schema.minLength === "number" &&
    typeof value === "string" &&
    [...value].length < schema.minLength
  ) {
    fail("minLength");
  }
  if (Array.isArray(schema.required) && typeof value === "object" && value !== null) {
    for (const name of schema.required) {
      if (!(name in value)) fail(`required ${name}`);
    }
  }
  if (typeof value === "object" && value !== null && !Array.isArray(value)) {
    const properties = schema.properties || {};
    for (const [name, sub] of Object.entries(properties)) {
      if (name in value) validateSchema(sub, value[name], `${pointer}/${name}`);
    }
    if (schema.additionalProperties === false) {
      for (const name of Object.keys(value)) {
        if (!(name in properties)) fail(`additionalProperties ${name}`);
      }
    }
  }
  if (schema.items && Array.isArray(value)) {
    value.forEach((item, index) => validateSchema(schema.items, item, `${pointer}/${index}`));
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
