import assert from "node:assert/strict";
import test from "node:test";

import { problems, scanSource, testFiles } from "./check-test-flakiness.mjs";

const categories = (file, source) => scanSource(file, source).map((finding) => finding.category);
const rust = (body) => `#[cfg(test)]\nmod tests {\n${body}\n}\n`;
const run = (source, entries = []) =>
  problems(new Map([["crates/a/src/tests.rs", source]]), entries).messages;
const entry = (count, reason = "reviewed") => ({
  path: "crates/a/src/tests.rs",
  category: "sleep",
  count,
  reason,
});

test("each source of randomness is found in test code", () => {
  const body = [
    "tokio::time::sleep(pause).await;",
    "assert!(started.elapsed() < limit);",
    'TcpListener::bind("127.0.0.1:21531");',
    "let port = pick_port().await;",
    'std::env::set_var("HOME", dir);',
    "builder.relay_mode(RelayMode::Default);",
  ].join("\n");
  assert.deepEqual(categories("crates/a/src/lib.rs", rust(body)).sort(), [
    "clock",
    "environment",
    "fixed port",
    "guessed port",
    "public relay",
    "sleep",
  ]);
  assert.deepEqual(categories("scripts/a.test.mjs", 'process.env.A = "1";\nawait sleep(5);'), [
    "sleep",
    "environment",
  ]);
});

test("production code, comments and strings are not findings", () => {
  assert.deepEqual(categories("crates/a/src/lib.rs", "fn f() { sleep(pause); }"), []);
  assert.deepEqual(categories("scripts/a.mjs", "await sleep(5);"), []);
  assert.deepEqual(categories("crates/a/src/tests.rs", '// sleep(1)\nlet s = "sleep(1)";'), []);
});

test("an ephemeral port and a shutdown limit are fine", () => {
  const source = 'bind("127.0.0.1:0");\nowner.shutdown(\n  std::time::Instant::now() + limit);';
  assert.deepEqual(categories("crates/a/src/tests.rs", source), []);
});

test("a module declared only for tests is test code, with the modules it declares", () => {
  const found = testFiles(
    new Map([
      ["src/lib.rs", "#[cfg(test)]\nmod support;\nmod real;"],
      ["src/support.rs", "mod inner;"],
      ["src/support/inner.rs", ""],
      ["src/real.rs", ""],
    ]),
  );
  assert.deepEqual([...found].sort(), ["src/support.rs", "src/support/inner.rs"]);
});

test("a new finding fails, a listed one passes", () => {
  assert.match(run("sleep(a);")[0], /sleep — 1, разрешено 0/);
  assert.deepEqual(run("sleep(a);", [entry(1)]), []);
  assert.match(run("sleep(a);\nsleep(b);", [entry(1)])[0], /разрешено 1/);
});

test("the list only shrinks and every entry says why", () => {
  assert.match(run("sleep(a);", [entry(2)])[0], /уменьшите count/);
  assert.match(run("", [entry(1)])[0], /уберите запись/);
  assert.match(run("sleep(a);", [entry(1, " ")])[0], /без причины/);
});
