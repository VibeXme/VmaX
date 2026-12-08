import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [apk, dexdump] = process.argv.slice(2);
if (!apk || !dexdump) throw new Error("Usage: verify-android-decoder.mjs <apk> <dexdump>");

// dexdump can't mmap dex files inside an APK on Windows, so extract them first.
const dir = mkdtempSync(join(tmpdir(), "vmax-dex-"));
let dex;
try {
  // Windows' bsdtar reads zips; a GNU tar earlier on PATH (Git Bash) does not.
  const unpack = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:/Windows", "System32", "tar.exe") : "unzip";
  execFileSync(unpack, process.platform === "win32" ? ["-xf", apk, "-C", dir, "classes*.dex"] : ["-q", apk, "classes*.dex", "-d", dir]);
  const files = readdirSync(dir).filter((name) => name.endsWith(".dex")).map((name) => join(dir, name));
  if (!files.length) throw new Error("Release APK contains no classes.dex");
  dex = execFileSync(dexdump, files, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
} finally {
  rmSync(dir, { recursive: true, force: true });
}
const decoder = dex.split(/^Class #\d+/m).find((entry) =>
  /^\s*Class descriptor\s*:\s*'Lcom\/vmax\/app\/VmaxLowLatencyDecoder;'\s*$/m.test(entry)
);
const methods = new Map(
  [...(decoder ?? "").matchAll(
    /^[ \t]*name[ \t]*:[ \t]*'([^']+)'\r?\n[ \t]*type[ \t]*:[ \t]*'([^']+)'\r?\n[ \t]*access[ \t]*:[^\r\n]*\bSTATIC\b/gm,
  )].map(([, name, descriptor]) => [name, descriptor]),
);

for (const [name, descriptor] of [
  ["onNativeVideoFrame", "([BJIIIZ)V"],
  ["layoutSurface", "(Landroid/app/Activity;Landroid/webkit/WebView;IIIIZ)V"],
  ["resetSession", "()V"],
  ["maxRefreshHz", "(Landroid/app/Activity;)I"],
  ["nativeReportDecoded", "(I)V"],
  ["nativeNotifyFrameRendered", "(I)V"],
]) {
  if (methods.get(name) !== descriptor) {
    throw new Error(`Release APK is missing the JNI entry point ${name}${descriptor}`);
  }
}
console.log("Android decoder JNI entry points verified in the release APK.");
