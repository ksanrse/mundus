import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { verifyLocalReleaseManifest } from "./release-channel-local.mjs";
import { manifestBytes } from "./release-manifest.mjs";
import {
  assessLatestBadge,
  readLatestBadge,
  resolveChannelVersion,
} from "./verify-release-channel.mjs";
import { resolveVerifyTarget } from "./verify-release-target.mjs";

const hash = (bytes) => createHash("sha512").update(bytes).digest("base64");

test("the verify target resolves the platform; all read manifest.json", () => {
  assert.deepEqual(resolveVerifyTarget(["node", "verify-release-channel.mjs"]), {
    platform: "win",
    repo: "makekosmos/cortex",
    manifestFile: "manifest.json",
    version: null,
  });
  assert.deepEqual(
    resolveVerifyTarget(["node", "verify-release-channel.mjs", "--platform", "mac"]),
    { platform: "mac", repo: "makekosmos/cortex", manifestFile: "manifest.json", version: null },
  );
  assert.deepEqual(
    resolveVerifyTarget(["node", "verify-release-channel.mjs", "--platform", "linux"]),
    {
      platform: "linux",
      repo: "makekosmos/cortex",
      manifestFile: "manifest.json",
      version: null,
    },
  );
  assert.throws(
    () => resolveVerifyTarget(["node", "verify-release-channel.mjs", "--platform", "freebsd"]),
    /Unknown platform/,
  );
});

test("resolveChannelVersion uses --version, then the pin; never a package manifest", async () => {
  const dir = await mkdtemp(path.join(os.tmpdir(), "mundus-channel-version-"));
  try {
    assert.equal(
      resolveChannelVersion({ version: "0.11.0-nightly.1", platform: "win", root: dir }),
      "0.11.0-nightly.1",
    );

    await mkdir(path.join(dir, "desktop"), { recursive: true });
    await writeFile(
      path.join(dir, "desktop", "release-versions.json"),
      JSON.stringify({ win: "1.2.3", mac: "1.2.3" }, null, 2) + "\n",
    );
    await writeFile(
      path.join(dir, "desktop", "package.json"),
      JSON.stringify({ version: "9.9.9" }) + "\n",
    );
    assert.equal(resolveChannelVersion({ platform: "win", root: dir }), "1.2.3");
    assert.equal(resolveChannelVersion({ platform: "mac", root: dir }), "1.2.3");
    assert.equal(
      resolveChannelVersion({ version: "0.11.0-nightly.1", platform: "win", root: dir }),
      "0.11.0-nightly.1",
    );

    const empty = await mkdtemp(path.join(os.tmpdir(), "mundus-channel-version-empty-"));
    try {
      assert.throws(
        () => resolveChannelVersion({ platform: "win", root: empty }),
        /pass --version|release-versions\.json|cannot read/,
      );
    } finally {
      await rm(empty, { recursive: true, force: true });
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("verify-release-channel no longer reads a package manifest", async () => {
  const source = await readFile(
    fileURLToPath(new URL("./verify-release-channel.mjs", import.meta.url)),
    "utf8",
  );
  assert.equal(source.includes("package.json"), false);
  assert.match(source, /export function resolveChannelVersion/);
});

function localManifest(installer, { platform = "win", file = "Mundus-Setup-1.2.3.exe" } = {}) {
  return {
    schema: "mundus-release-manifest",
    schema_version: 1,
    product: "mundus",
    version: "1.2.3",
    channel: "production",
    source: {
      repository: "makekosmos/cortex",
      commit: "a".repeat(40),
      toolchain: { node: "24.15.0", rust: "1.95.0" },
    },
    compatibility: { engine_api: "1.0.0" },
    platforms: {
      [platform]: {
        file,
        url: `https://github.com/makekosmos/cortex/releases/download/v1.2.3/${file}`,
        size: installer.length,
        sha512: hash(installer),
        target: "x86_64-pc-windows-msvc",
        commit: "a".repeat(40),
        released_at: "2026-10-05T10:00:00.000Z",
      },
    },
  };
}

test("manifest.json is checked against the installer next to it (KOS-350)", async () => {
  const directory = await mkdtemp(path.join(os.tmpdir(), "mundus-manifest-local-"));
  try {
    const installer = Buffer.from("installer");
    await writeFile(path.join(directory, "Mundus-Setup-1.2.3.exe"), installer);
    await writeFile(path.join(directory, "manifest.json"), manifestBytes(localManifest(installer)));
    assert.equal(verifyLocalReleaseManifest(directory, "1.2.3", "win").version, "1.2.3");
    assert.throws(() => verifyLocalReleaseManifest(directory, "1.2.4", "win"), /version/);
    assert.throws(() => verifyLocalReleaseManifest(directory, "1.2.3", "mac"), /no mac entry/);
    await writeFile(path.join(directory, "Mundus-Setup-1.2.3.exe"), "tampered");
    assert.throws(() => verifyLocalReleaseManifest(directory, "1.2.3", "win"), /artifact mismatch/);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test("a nightly passes when Latest is missing, and fails only if it took the badge", () => {
  const nightly = "0.11.0-nightly.1";
  assert.equal(assessLatestBadge(nightly, { absent: true }).pass, true);
  assert.equal(assessLatestBadge(nightly, { ok: true, version: "0.10.4" }).pass, true);
  assert.equal(assessLatestBadge(nightly, { ok: true, version: nightly }).pass, false);
  assert.equal(assessLatestBadge(nightly, { ok: false, error: "HTTP 500" }).pass, false);
  assert.equal(assessLatestBadge("0.11.0", { absent: true }).pass, false);
  assert.equal(assessLatestBadge("0.11.0", { ok: true, version: "0.11.0" }).pass, true);
});

test("readLatestBadge treats a 404 as absent and does not retry", async () => {
  let calls = 0;
  const fetchImpl = async () => {
    calls += 1;
    return { status: 404, ok: false, statusText: "Not Found", text: async () => "" };
  };
  const result = await readLatestBadge(
    "https://github.com/makekosmos/cortex/releases/latest/download/manifest.json",
    { fetchImpl },
  );
  assert.deepEqual(result, { ok: false, absent: true });
  assert.equal(calls, 1);
});
