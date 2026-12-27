import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const checker = fileURLToPath(new URL("./check-source-size.mjs", import.meta.url));

function lines(count) {
  return Array.from({ length: count }, (_, index) => `// line ${index + 1}`).join("\n");
}

async function runFixture(files) {
  const root = await mkdtemp(path.join(os.tmpdir(), "cortex-source-size-"));
  try {
    for (const [relative, content] of Object.entries(files)) {
      const target = path.join(root, relative);
      await mkdir(path.dirname(target), { recursive: true });
      await writeFile(target, content, "utf8");
    }
    return spawnSync(process.execPath, [checker, "--root", root], {
      encoding: "utf8",
      windowsHide: true,
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

test("rejects Rust include! source fragments", async () => {
  const result = await runFixture({
    "src/lib.rs": 'mod sync { include!("sync/connection.rs"); }\n',
    "src/dynamic.rs": 'include!(concat!("sync/", "connection.rs"));\n',
    "src/sync/connection.rs": "pub fn connect() {}\n",
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /include! source-fragment check failed/);
  assert.match(result.stderr, /lib\.rs: Rust source fragments must be ordinary modules/);
  assert.match(result.stderr, /dynamic\.rs: Rust source fragments must be ordinary modules/);
});

test("does not mistake include_str! or include_bytes! for source fragments", async () => {
  const result = await runFixture({
    "src/lib.rs":
      'const _: &str = include_str!("message.txt");\nconst _: &[u8] = include_bytes!("asset.bin");\n',
    "src/message.txt": "text",
    "src/asset.bin": "bytes",
  });
  assert.equal(result.status, 0, result.stderr);
});

test("accepts exactly 500 lines and ignores generated dependencies", async () => {
  const result = await runFixture({
    "src/limit.rs": lines(500),
    "node_modules/generated.mjs": lines(900),
    "vendor/example/src/part7.rs": lines(900),
  });
  assert.equal(result.status, 0, result.stderr);
});

test("warns but passes between 300 and 500 lines", async () => {
  const quiet = await runFixture({ "src/small.rs": lines(300) });
  assert.equal(quiet.status, 0, quiet.stderr);
  assert.doesNotMatch(quiet.stderr, /warning/);

  const result = await runFixture({ "src/medium.mjs": lines(301) });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /source size warning: 1 file/);
  assert.match(result.stderr, /medium\.mjs: 301 lines \(aim for 300\)/);
});

test("rejects a new source file above 500 lines", async () => {
  const result = await runFixture({ "src/new-module.mjs": lines(501) });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /new-module\.mjs: 501 lines \(max 500\)/);
});

test("rejects part-numbered paths even when a legacy baseline lists them", async () => {
  const result = await runFixture({
    "scripts/source-part-baseline.json": JSON.stringify(["src/part01.rs"]),
    "src/part01.rs": lines(20),
    "src/tests_part02.rs": lines(20),
    "src/part3a.rs": lines(20),
    "src/part01_helpers.rs": lines(20),
    "src/tests_part02_extra.rs": lines(20),
    "src/part3.test.rs": lines(20),
    "src/part_01.rs": lines(20),
    "src/part-01.rs": lines(20),
    "src/part4/helpers.rs": lines(20),
    "src/counterpart1.rs": lines(20),
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /part-numbered source check failed \(9 file\(s\)\)/);
  assert.match(result.stderr, /move it into a semantic module/);
  assert.match(result.stderr, /src\/tests_part02\.rs/);
  assert.match(result.stderr, /src\/part3a\.rs/);
  assert.match(result.stderr, /src\/part01_helpers\.rs/);
  assert.match(result.stderr, /src\/tests_part02_extra\.rs/);
  assert.match(result.stderr, /src\/part3\.test\.rs/);
  assert.match(result.stderr, /src\/part_01\.rs/);
  assert.match(result.stderr, /src\/part-01\.rs/);
  assert.match(result.stderr, /src\/part4\/helpers\.rs/);
  assert.doesNotMatch(result.stderr, /counterpart1\.rs/);
});

test("accepts normal semantic source paths", async () => {
  const result = await runFixture({
    "src/objects/write.rs": lines(20),
    "src/objects/query.rs": lines(20),
    "src/tests_objects.rs": lines(20),
  });
  assert.equal(result.status, 0, result.stderr);
});

test("retired Godfile paths cannot reuse an old exemption", async () => {
  const result = await runFixture({ "runtime/src/integrations.rs": lines(501) });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /runtime\/src\/integrations\.rs: 501 lines/);
});

test("core/ is first-party and checked like everything else", async () => {
  const result = await runFixture({ "core/crates/kernel/src/big.rs": lines(501) });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /core\/crates\/kernel\/src\/big\.rs: 501 lines \(max 500\)/);
});

test("only the explicit debt baseline is grandfathered", async () => {
  const result = await runFixture({
    "runtime/src/engine_control.rs": lines(501),
    "runtime/src/main.rs": lines(501),
    "runtime/src/usage_tracker/mod.rs": lines(501),
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /3 grandfathered file/);
});

test("pruned baseline entries under 500 lines are no longer exempt", async () => {
  const pruned = [
    "runtime/src/mundus_core_host.rs",
    "runtime/src/db_backup.rs",
    "runtime/src/manager_api.rs",
    "runtime/src/engine_api/server.rs",
    "runtime/src/package_store.rs",
    "runtime/src/grant_authority.rs",
    "runtime/src/handle_relative_fs.rs",
    "runtime/src/runtime_grants.rs",
  ];
  const result = await runFixture(Object.fromEntries(pruned.map((file) => [file, lines(501)])));
  assert.equal(result.status, 1);
  for (const file of pruned) {
    const pattern = `${file.replaceAll(".", "\\.")}: 501 lines \\(max 500\\)`;
    assert.match(result.stderr, new RegExp(pattern));
  }
});

test("moved packages/ sources are no longer grandfathered", async () => {
  const result = await runFixture({
    "packages/huawei-health/src/lib.rs": lines(565),
    "runtime/src/package_service/integrations/huawei_login.rs": lines(541),
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /packages\/huawei-health\/src\/lib\.rs: 565 lines \(max 500\)/);
  assert.match(result.stderr, /huawei_login\.rs: 541 lines \(max 500\)/);
});
