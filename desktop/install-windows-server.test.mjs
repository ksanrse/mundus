import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { test } from "node:test";

const REPO_ROOT = path.resolve(import.meta.dirname, "..");
const INSTALLER = path.join(REPO_ROOT, "desktop", "install-windows-server.ps1");

test("installer pins the decided per-user layout and refusals", async () => {
  const script = await readFile(INSTALLER, "utf8");
  assert.match(script, /'Programs\\mundus-server'/); // binary dir leaf
  assert.match(script, /MUNDUS_SERVER_CONFIG_DIR 'APPDATA' 'mundus-server'/); // config leaf
  assert.match(script, /MUNDUS_SERVER_DATA_DIR 'LOCALAPPDATA' 'mundus-server'/); // data leaf
  assert.match(script, /\$TaskName = 'MundusServer'/);
  assert.match(script, /ONLOGON/);
  assert.match(script, /\/RL', 'LIMITED'/); // never elevated
  assert.match(script, /engine\.lock\.json/); // Desktop-dir refusal
  assert.match(script, /-WindowStyle Hidden/); // headless task action
  assert.match(script, /-EncodedCommand/);
  assert.match(script, /--data-dir/); // data dir pinned in the action
  assert.match(script, /MUNDUS_CONNECTORS_BUNDLE_DIR/); // bundle env pin in the action
  assert.match(script, /\$BundleName = 'connectors-bundle'/);
  assert.match(script, /\$BundlePath = Join-Path \$ProgramsDir \$BundleName/);
  assert.match(script, /\$BinName, \$InstallerName, \$BundleName/); // required archive members
  assert.match(script, /Remove-Item -LiteralPath \$BundlePath -Recurse -Force/); // uninstall removes the payload
  assert.match(script, /IsInRole/); // elevated-run refusal for real installs
  assert.match(script, /\$isolated = \$env:MUNDUS_SERVER_PROGRAMS_DIR -and/); // isolated mode needs all three overrides
  assert.doesNotMatch(script, /Get-FileHash/); // .NET hashing: some PS builds (CI runners) lack the cmdlet
  assert.doesNotMatch(script, /MUNDUS_SERVER_CONFIG_DIR 'APPDATA' 'mundus'/); // no Desktop collision
});

test("the PowerShell parser accepts the installer", async (t) => {
  const shell = spawnSync(
    "powershell.exe",
    ["-NoProfile", "-Command", "$PSVersionTable.PSVersion.Major"],
    { encoding: "utf8" },
  );
  if (shell.error || shell.status !== 0) {
    t.skip("no Windows PowerShell on this host");
    return;
  }
  const parse = spawnSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-Command",
      "$t=$null;$e=$null;" +
        `[System.Management.Automation.Language.Parser]::ParseFile('${INSTALLER}',[ref]$t,[ref]$e)|Out-Null;` +
        "if($e -and $e.Count){$e|ForEach-Object{Write-Output $_.Message};exit 1}else{exit 0}",
    ],
    { encoding: "utf8" },
  );
  assert.equal(parse.status, 0, parse.stdout + parse.stderr);
});
