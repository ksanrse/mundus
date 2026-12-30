import assert from "node:assert/strict";
import test from "node:test";

import { problems } from "./check-live-data.mjs";

const messages = (file, source, entries = []) => problems([[file, source]], entries).messages;

test("a raw database open outside the gate fails", () => {
  const source = "fn open(path: &Path) { rusqlite::Connection::open(path); }";
  assert.match(messages("runtime/src/new.rs", source)[0], /data_guard::sqlite/);
  assert.deepEqual(messages("core/crates/data-guard/src/sqlite.rs", source), []);
  const tests = `#[cfg(test)]\n#[allow(clippy::unwrap_used)]\nmod tests { ${source} }`;
  assert.deepEqual(messages("runtime/src/new.rs", tests), []);
});

test("a new lock file or data root reader must be reviewed", () => {
  const rust = 'fn lock() { read(dir.join("engine.lock.json")); }';
  assert.match(messages("manager/src/new.rs", rust)[0], /lock file/);
  const script = 'const dir = join(home, "Library", "Application Support");';
  assert.match(messages("scripts/new.mjs", script)[0], /user data root/);
  const entry = { path: "manager/src/new.rs", category: "lock file", count: 1 };
  assert.deepEqual(messages("manager/src/new.rs", rust, [entry]), []);
  assert.match(messages("manager/src/new.rs", "", [entry])[0], /уберите/);
});
