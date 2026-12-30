// The Manager's exe comes out of `nsh package` with a version resource naming
// only the app and a manifest without an execution level. Defender treats an
// exe with no company as a first-sight suspect (KOS-306), so both resources
// are replaced with the product's own before the installer takes the file.
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const RT_VERSION = 16;
const RT_MANIFEST = 24;

const MANIFEST = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
`;

const utf16 = (text) => Buffer.from(`${text}\0`, "utf16le");
const pad = (buffer) => Buffer.concat([buffer, Buffer.alloc((4 - (buffer.length % 4)) % 4)]);

/** One node of VS_VERSIONINFO: length, value length, type, key, value, children. */
function block(key, value, text, children = []) {
  let body = pad(Buffer.concat([Buffer.alloc(6), utf16(key)]));
  body = Buffer.concat([body, value]);
  for (const child of children) body = Buffer.concat([pad(body), child]);
  body.writeUInt16LE(body.length, 0);
  body.writeUInt16LE(text ? value.length / 2 : value.length, 2);
  body.writeUInt16LE(text ? 1 : 0, 4);
  return body;
}

export function versionResource(strings, version) {
  const [major, minor, patch] = version.split("-")[0].split(".").map(Number);
  const fixed = Buffer.alloc(52);
  const high = ((major << 16) | minor) >>> 0;
  const low = (patch << 16) >>> 0;
  [0xfeef04bd, 0x00010000, high, low, high, low, 0x3f, 0, 0x00040004, 1].forEach((field, index) =>
    fixed.writeUInt32LE(field, index * 4),
  );
  const table = block(
    "040904B0",
    Buffer.alloc(0),
    true,
    Object.entries(strings).map(([key, value]) => block(key, utf16(value), true)),
  );
  return block("VS_VERSION_INFO", fixed, false, [
    block("StringFileInfo", Buffer.alloc(0), true, [table]),
    block("VarFileInfo", Buffer.alloc(0), true, [
      block("Translation", Buffer.from([0x09, 0x04, 0xb0, 0x04]), false),
    ]),
  ]);
}

// Resource id 1, language neutral: the slots `nsh package` wrote.
const UPDATE_RESOURCES = `
param($exe, $version, $manifest)
$ErrorActionPreference = 'Stop'
Add-Type -Namespace Mundus -Name Res -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern IntPtr BeginUpdateResource(string file, bool deleteExisting);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool UpdateResource(IntPtr update, IntPtr type, IntPtr name, ushort language, byte[] data, uint size);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool EndUpdateResource(IntPtr update, bool discard);
'@
$update = [Mundus.Res]::BeginUpdateResource($exe, $false)
if ($update -eq [IntPtr]::Zero) { throw "BeginUpdateResource failed" }
foreach ($item in @(@(${RT_VERSION}, $version), @(${RT_MANIFEST}, $manifest))) {
  $data = [IO.File]::ReadAllBytes($item[1])
  if (-not [Mundus.Res]::UpdateResource($update, [IntPtr]$item[0], [IntPtr]1, 0, $data, $data.Length)) {
    throw "UpdateResource failed"
  }
}
if (-not [Mundus.Res]::EndUpdateResource($update, $false)) { throw "EndUpdateResource failed" }
`;

export function stampExe(exe, version) {
  const work = mkdtempSync(path.join(tmpdir(), "mundus-stamp-"));
  try {
    const script = path.join(work, "stamp.ps1");
    const versionFile = path.join(work, "version.bin");
    const manifestFile = path.join(work, "app.manifest");
    writeFileSync(script, UPDATE_RESOURCES);
    writeFileSync(manifestFile, MANIFEST);
    writeFileSync(
      versionFile,
      versionResource(
        {
          CompanyName: "Kazui",
          FileDescription: "Mundus Manager",
          FileVersion: version.split("-")[0],
          InternalName: "Mundus",
          LegalCopyright: "Copyright (C) Kazui",
          OriginalFilename: path.basename(exe),
          ProductName: "Mundus",
          ProductVersion: version,
        },
        version,
      ),
    );
    const result = spawnSync(
      "powershell",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script, exe, versionFile, manifestFile],
      { stdio: "inherit", windowsHide: true },
    );
    if (result.status !== 0) throw new Error(`cannot stamp ${exe}`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}
