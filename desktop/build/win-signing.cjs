// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/win-signing.cjs - P-RELEASE.6 (ADR-0447): Windows Authenticode through Azure Artifact
// Signing, applied identically to the Agent and Creator Windows builds.
//
// One switch. CI sets LUCID_WIN_AZURE_SIGN=1 ONLY when the AZURE_CLIENT_ID secret exists (the "Configure
// code-signing" step of build-desktop.yml and build-creator.yml), so forks, local builds and secretless
// runs stay unsigned instead of failing. With the switch on, electron-builder's own Azure signer
// (app-builder-lib/out/codeSign/windowsSignAzureManager.js) signs every exe, the msi and the appx with
// Invoke-TrustedSigning, and THROWS when AZURE_TENANT_ID / AZURE_CLIENT_ID / AZURE_CLIENT_SECRET are
// missing: a build that was asked to sign never ships unsigned bytes.
//
// Why an env switch and not `-c.win.azureSignOptions.*` on the command line: combined with
// `--config <file>`, electron-builder turns the file into `extends` UNDER package.json's build block
// (electron-builder/out/builder.js normalizeOptions + app-builder-lib getConfig), so the Creator build
// resolved Agent's appId and output directory. Measured 2026-10-14; see ADR-0447.

const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

// The Artifact Signing account and Public Trust certificate profile (subscription "Azure subscription 1",
// resource group rg-tl187-codesigning, East US). None of these are secrets: the credential is the Entra
// app's client secret, which only CI holds.
const AZURE_ARTIFACT_SIGNING = Object.freeze({
  endpoint: "https://eus.codesigning.azure.net/",
  codeSigningAccountName: "techlead187signing",
  certificateProfileName: "techlead187-public",
  // Artifact Signing certificates live 72 hours. Without an RFC 3161 timestamp every signature would
  // stop validating when its certificate expires.
  TimestampRfc3161: "http://timestamp.acs.microsoft.com",
  TimestampDigest: "SHA256",
});

// The profile's certificate subject, exactly as Azure issues it. desktop/package.json appx.publisher
// must equal it byte for byte, or signtool refuses to sign the appx and the Windows build fails.
const CERTIFICATE_SUBJECT = "CN=TECHLEAD 187 LLC, O=TECHLEAD 187 LLC, L=Sun City Center, S=Florida, C=US";

// The subject's CN. electron-builder writes it into app-update.yml, and electron-updater refuses an
// update whose Authenticode signer CN differs. Unset (the Azure path never derives it from a cert file),
// the updater would verify nothing.
const PUBLISHER_NAME = "TECHLEAD 187 LLC";

// P-RELEASE.10 (ADR-0867): the PE files besides .exe that the app loads. electron-builder signs only .exe
// (WinPackager.shouldSignFile). Windows Smart App Control blocks an UNSIGNED image a signed exe loads, and
// the omp agent died on such PCs with "Failed to load pi_natives native addon for win32-x64":
// pi_natives.win32-x64.node shipped unsigned beside a signed omp.exe and bun.exe. A .node addon and a
// Python .pyd extension are DLLs under another name.
const SIGNED_PE_EXTENSIONS = Object.freeze([".node", ".dll", ".pyd"]);

// Never touched, whatever their signature says: MXC keeps Microsoft's signature byte for byte because
// mxc_runtime.ts pins every file by sha256 (issue #735, mxc-unsigned.cjs).
const KEEP_AS_SHIPPED = Object.freeze([path.join("resources", "mxc")]);

/** Every SIGNED_PE_EXTENSIONS file under appOutDir, minus KEEP_AS_SHIPPED. */
function loadableImages(appOutDir) {
  const skip = KEEP_AS_SHIPPED.map((d) => path.join(appOutDir, d));
  const out = [];
  const walk = (dir) => {
    if (skip.includes(dir)) return;
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile() && SIGNED_PE_EXTENSIONS.includes(path.extname(e.name).toLowerCase())) out.push(p);
    }
  };
  walk(appOutDir);
  return out;
}

// One PowerShell call: for each file, true when it already carries a VALID and TIMESTAMPED Authenticode
// signature (Microsoft, the PSF, DuckDB, ...), which Smart App Control accepts as it is. Indexes, not paths,
// come back, so no path is ever re-parsed. Anything unexpected THROWS: the build fails, it does not guess.
function alreadySigned(files) {
  if (!files.length) return [];
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "lucid-sigcheck-"));
  try {
    const list = path.join(dir, "files.txt");
    fs.writeFileSync(list, files.join("\n"), "utf8");
    const script =
      `$i = 0; foreach ($f in Get-Content -LiteralPath '${list.replace(/'/g, "''")}' -Encoding UTF8) { ` +
      `$s = Get-AuthenticodeSignature -LiteralPath $f; ` +
      `Write-Output ("{0} {1}" -f $i, [int]($s.Status -eq 'Valid' -and $null -ne $s.TimeStamperCertificate)); $i++ }`;
    const r = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { encoding: "utf8", maxBuffer: 16 << 20 });
    if (r.status !== 0) throw new Error(`Get-AuthenticodeSignature failed (${r.status}): ${r.stderr || r.error}`);
    const lines = r.stdout.trim().split(/\r?\n/);
    if (lines.length !== files.length) throw new Error(`Get-AuthenticodeSignature answered ${lines.length} of ${files.length} files`);
    return lines.map((l, i) => {
      const m = /^(\d+) ([01])$/.exec(l.trim());
      if (!m || Number(m[1]) !== i) throw new Error(`Get-AuthenticodeSignature: unexpected line "${l}"`);
      return m[2] === "1";
    });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

// The afterSign hook: sign every loadable image that has no valid, timestamped signature of its own, with
// the signer electron-builder is configured with (context.packager.sign: Azure or the .pfx, same
// timestamping as the exe files). An image a vendor already signed keeps its vendor's signature and bytes:
// re-signing Microsoft's files is how #735 broke MXC, and the VC++ runtime is redistributable unmodified.
async function signUnsignedImages(context, check = alreadySigned) {
  if (context.electronPlatformName !== "win32") return { signed: [], kept: [] };
  const files = loadableImages(context.appOutDir);
  const ok = check(files);
  const todo = files.filter((_, i) => !ok[i]);
  const kept = files.filter((_, i) => ok[i]);
  for (let i = 0; i < todo.length; i += 4) {
    await Promise.all(
      todo.slice(i, i + 4).map(async (f) => {
        if (!(await context.packager.sign(f))) throw new Error(`P-RELEASE.10: ${f} was not signed although a Windows signer is configured`);
      }),
    );
  }
  console.log(`  \u2022 P-RELEASE.10: signed ${todo.length} unsigned .node/.dll/.pyd images, kept ${kept.length} vendor-signed as shipped`);
  return { signed: todo, kept };
}

function azureSigningEnabled(env = process.env) {
  return env.LUCID_WIN_AZURE_SIGN === "1";
}

// P-RELEASE.7 (ADR-0450): a RELEASE run is any run whose Windows bytes reach a GitHub Release (a tag
// push, a publish_latest or beta_release dispatch). CI sets LUCID_RELEASE_RUN=1 on exactly those runs.
function releaseRun(env = process.env) {
  return env.LUCID_RELEASE_RUN === "1";
}

// True when SOME Windows signer is configured: Azure Artifact Signing, or the .pfx fallback
// (electron-builder reads CSC_LINK itself).
function windowsSignerConfigured(env = process.env) {
  return azureSigningEnabled(env) || Boolean(env.CSC_LINK);
}

// Returns cfg unchanged when no signer is configured; otherwise a copy with the signUnsignedImages afterSign
// hook, whose `win` block signs through Azure when it is switched on (the .pfx fallback uses CSC_LINK).
// A release run with no signer THROWS here, inside electron-builder's own config load, so the gate is
// the build itself and not only the workflow step in front of it: unsigned Windows bytes never reach a
// Release even if the workflow is edited or run some other way. Test builds stay free to be unsigned.
function withWindowsSigning(cfg, env = process.env) {
  if (releaseRun(env) && !windowsSignerConfigured(env)) {
    throw new Error(
      "P-RELEASE.7: this is a release run (LUCID_RELEASE_RUN=1) but no Windows signer is configured. " +
        "Stable, beta and rolling-latest Windows builds must be Authenticode-signed by TECHLEAD 187 LLC: " +
        "set LUCID_WIN_AZURE_SIGN=1 with the Azure Artifact Signing credentials, or CSC_LINK for the .pfx fallback.",
    );
  }
  if (!windowsSignerConfigured(env)) return cfg;
  if (cfg.afterSign) throw new Error("withWindowsSigning: the build already has an afterSign hook; chain it here before adding a second one");
  const signed = { ...cfg, afterSign: signUnsignedImages };
  if (!azureSigningEnabled(env)) return signed;
  const win = cfg.win || {};
  return {
    ...signed,
    win: {
      ...win,
      azureSignOptions: { ...AZURE_ARTIFACT_SIGNING },
      signtoolOptions: { ...win.signtoolOptions, publisherName: PUBLISHER_NAME },
    },
  };
}

module.exports = {
  AZURE_ARTIFACT_SIGNING,
  CERTIFICATE_SUBJECT,
  PUBLISHER_NAME,
  SIGNED_PE_EXTENSIONS,
  alreadySigned,
  azureSigningEnabled,
  loadableImages,
  releaseRun,
  signUnsignedImages,
  windowsSignerConfigured,
  withWindowsSigning,
};
