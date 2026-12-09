// Self-check: presets keep the 1080p60 floor and performance modes round-trip.
import assert from "node:assert/strict";
import { builtinPresets, PERFORMANCE_MODES, performanceModeOf, performanceModePatch } from "../src/config/presets.ts";

// defaults.ts uses extensionless imports Node cannot resolve, so mirror the fields used here.
const nvenc = { preset: 3, quarterPass: true, aqStrength: 8, minQp: 17, vbvFrames: 1, intraRefresh: true, refreshPeriod: 120, refreshFrames: 60 };
const DEFAULT_VMAX_CONFIG: any = { video: { resolution: "1080p", framerate: 60, framePacing: "motion", nvenc }, network: {}, audio: {} };
const order = ["720p", "1080p", "1440p", "4K"];
const presets = builtinPresets(DEFAULT_VMAX_CONFIG as any);
assert.equal(presets.length, 3);
for (const p of presets ) {
  assert.ok(order.indexOf(p.video.resolution) >= 1 && p.video.framerate >= 60, `${p.id} below 1080p60`);
}
for (const mode of PERFORMANCE_MODES) {
  const video = { ...DEFAULT_VMAX_CONFIG.video, ...performanceModePatch(DEFAULT_VMAX_CONFIG.video, mode.id) };
  assert.equal(performanceModeOf(video), mode.id);
  assert.equal(video.framerate, DEFAULT_VMAX_CONFIG.video.framerate, "mode must not change frame rate");
}
const custom = { ...DEFAULT_VMAX_CONFIG.video, nvenc: { ...DEFAULT_VMAX_CONFIG.video.nvenc, preset: 1 } };
assert.equal(performanceModeOf(custom as any), null);
console.log("presets OK");
