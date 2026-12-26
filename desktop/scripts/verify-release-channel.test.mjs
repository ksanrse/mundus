import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { readUnpinnedChannelVersion } from "./release-version.mjs";
import { resolveChannelVersion } from "./verify-release-channel.mjs";

// Tests for the linux platform path of verify-release-channel (the 0.12.0
// stable release published fine but `just verify-channel-linux` aborted on
// version resolution: the script only knew the win/mac pins). The linux
// server channel carries no committed pin (KOS-233), so it resolves from
// --version, then MUNDUS_BUILD_VERSION (the publish job exports it), then a
// linux pin key if one ever appears.

async function pinRoot(versions) {
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-verify-linux-"));
  await mkdir(path.join(root, "desktop"), { recursive: true });
  await writeFile(
    path.join(root, "desktop", "release-versions.json"),
    JSON.stringify(versions, null, 2) + "\n",
  );
  return root;
}

// MUNDUS_BUILD_VERSION is process-global; every test that touches it
// restores the original value so no test leaks env into another.
async function withBuildVersion(value, fn) {
  const original = process.env.MUNDUS_BUILD_VERSION;
  try {
    if (value === undefined) delete process.env.MUNDUS_BUILD_VERSION;
    else process.env.MUNDUS_BUILD_VERSION = value;
    return await fn();
  } finally {
    if (original === undefined) delete process.env.MUNDUS_BUILD_VERSION;
    else process.env.MUNDUS_BUILD_VERSION = original;
  }
}

test("linux resolves --version first, ahead of env and pin", async () => {
  const root = await pinRoot({ win: "1.2.3", mac: "1.2.3", linux: "4.5.6" });
  try {
    await withBuildVersion("7.8.9", async () => {
      assert.equal(
        resolveChannelVersion({ version: "0.12.0", platform: "linux", root }),
        "0.12.0",
      );
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("linux resolves MUNDUS_BUILD_VERSION when no flag is passed (the publish job env)", async () => {
  const root = await pinRoot({ win: "1.2.3", mac: "1.2.3" });
  try {
    await withBuildVersion("0.12.0", async () => {
      assert.equal(resolveChannelVersion({ platform: "linux", root }), "0.12.0");
    });
    // A nightly carries X.Y.Z-nightly.N through the same env override.
    await withBuildVersion("0.13.0-nightly.2", async () => {
      assert.equal(resolveChannelVersion({ platform: "linux", root }), "0.13.0-nightly.2");
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("linux honors a linux pin key when one is present and no env is set", async () => {
  const root = await pinRoot({ win: "1.2.3", mac: "1.2.3", linux: "0.12.0" });
  try {
    await withBuildVersion(undefined, async () => {
      assert.equal(resolveChannelVersion({ platform: "linux", root }), "0.12.0");
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("linux fails closed with a clear message when no version source exists", async () => {
  const root = await pinRoot({ win: "1.2.3", mac: "1.2.3" });
  const empty = await mkdtemp(path.join(os.tmpdir(), "mundus-verify-linux-empty-"));
  try {
    await withBuildVersion(undefined, async () => {
      // Pin file without a linux key.
      assert.throws(
        () => resolveChannelVersion({ platform: "linux", root }),
        /pass --version <v>, set MUNDUS_BUILD_VERSION/,
      );
      // No pin file at all.
      assert.throws(
        () => resolveChannelVersion({ platform: "linux", root: empty }),
        /pass --version <v>, set MUNDUS_BUILD_VERSION/,
      );
    });
  } finally {
    await rm(root, { recursive: true, force: true });
    await rm(empty, { recursive: true, force: true });
  }
});

test("linux rejects a malformed MUNDUS_BUILD_VERSION instead of verifying the wrong tag", async () => {
  const root = await pinRoot({ win: "1.2.3", mac: "1.2.3" });
  try {
    await withBuildVersion("not-a-version", async () => {
      assert.throws(
        () => resolveChannelVersion({ platform: "linux", root }),
        /MUNDUS_BUILD_VERSION|Cannot determine version/,
      );
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("win and mac keep the pinned-channel resolution and reject unknown platforms", async () => {
  const root = await pinRoot({ win: "1.2.3", mac: "1.2.3" });
  try {
    await withBuildVersion(undefined, async () => {
      assert.equal(resolveChannelVersion({ platform: "win", root }), "1.2.3");
      assert.equal(resolveChannelVersion({ platform: "mac", root }), "1.2.3");
      assert.throws(() => resolveChannelVersion({ platform: "freebsd", root }), /Unknown platform/);
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("readUnpinnedChannelVersion returns null when neither env nor key exists", async () => {
  const root = await pinRoot({ win: "1.2.3", mac: "1.2.3" });
  try {
    await withBuildVersion(undefined, async () => {
      assert.equal(readUnpinnedChannelVersion({ platform: "linux", root }), null);
    });
    await withBuildVersion("0.12.0", async () => {
      assert.equal(readUnpinnedChannelVersion({ platform: "linux", root }), "0.12.0");
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
