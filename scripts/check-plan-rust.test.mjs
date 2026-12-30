import assert from "node:assert/strict";
import test from "node:test";
import { executePlan } from "./check-plan-commands.mjs";
import { createPlan } from "./check-plan.mjs";
import { testFilter, workspaceCrates } from "./check-plan-rust.mjs";

test("every workspace member has a package name", () => {
  const crates = workspaceCrates();
  assert.ok(crates.length > 10);
  assert.deepEqual(
    crates.filter((crate) => !crate.name),
    [],
  );
});

test("a crate change tests that crate and its dependants", () => {
  assert.equal(testFilter(["core/crates/net/src/lib.rs"]), "rdeps(=net)");
  assert.equal(
    testFilter(["runtime/crates/mundus-node/src/host.rs", "runtime/src/lib.rs"]),
    "rdeps(=engine) + rdeps(=mundus-node)",
  );
});

test("files read across crates select their readers", () => {
  assert.equal(testFilter(["runtime/src/main.rs"]), "rdeps(=engine) + rdeps(=engine-base)");
  assert.match(
    testFilter(["connectors/registry.json", "manager/src/app.rs"]),
    /rdeps\(=mundus-node\)/,
  );
});

test("a change no Rust test can observe runs none", () => {
  assert.equal(testFilter(["manager/src/app.rs"]), "none");
});

test("shared inputs and unplaced files test the whole workspace", () => {
  for (const path of [
    "Cargo.lock",
    "core/crates/net/Cargo.toml",
    "runtime/build.rs",
    ".github/workflows/ci.yml",
    ".config/nextest.toml",
    "runtime/scripts/test-lib.mjs",
    "runtime/crates/unlisted/src/lib.rs",
    "core/crates/unlisted/src/lib.rs",
  ])
    assert.equal(testFilter([path]), "", path);
});

test("the local gate passes the same filter to the test runner", () => {
  const plan = createPlan({ mode: "pre-push", files: ["core/crates/net/src/lib.rs"] });
  const commands = [];
  executePlan(plan, (command) => {
    commands.push(command);
    return 0;
  });
  const tests = commands.find((command) => command.name === "test:rust");
  assert.deepEqual(tests.args.slice(-2), ["-E", "rdeps(=net)"]);
  for (const name of ["source-size", "kernel-storage"])
    assert.ok(
      commands.some((command) => command.name === name),
      name,
    );
});
