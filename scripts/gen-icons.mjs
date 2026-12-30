// Generates app/tray icons procedurally (no external dependencies).
// Writes src-tauri/icons/icon-source.png (1024x1024) and tray-*.png (32x32).
// Run: node scripts/gen-icons.mjs
import { deflateSync } from "node:zlib";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src-tauri", "icons");
mkdirSync(outDir, { recursive: true });

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
}

function encodePng(width, height, rgba) {
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const raw = Buffer.alloc((width * 4 + 1) * height);
  for (let y = 0; y < height; y++) {
    raw[y * (width * 4 + 1)] = 0;
    rgba.copy(raw, y * (width * 4 + 1) + 1, y * width * 4, (y + 1) * width * 4);
  }
  return Buffer.concat([
    signature,
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const clamp01 = (v) => Math.max(0, Math.min(1, v));

function roundedRectCoverage(x, y, size, radius) {
  const half = size / 2;
  const dx = Math.abs(x - half) - (half - radius);
  const dy = Math.abs(y - half) - (half - radius);
  const outside = Math.hypot(Math.max(dx, 0), Math.max(dy, 0));
  const inside = Math.min(Math.max(dx, dy), 0);
  return clamp01(radius - (outside + inside) + 0.5);
}

function segmentDistance(px, py, x0, y0, x1, y1) {
  const vx = x1 - x0;
  const vy = y1 - y0;
  const wx = px - x0;
  const wy = py - y0;
  const t = clamp01((wx * vx + wy * vy) / (vx * vx + vy * vy));
  return Math.hypot(px - (x0 + t * vx), py - (y0 + t * vy));
}

// Power symbol: ring with a gap at the top + vertical bar through the gap.
function powerCoverage(x, y, size, scale) {
  const cx = size / 2;
  const cy = size / 2;
  const r = size * 0.3 * scale;
  const thickness = size * 0.085 * scale;
  const dx = x - cx;
  const dy = y - cy;
  const dist = Math.hypot(dx, dy);
  let angle = Math.atan2(dx, -dy); // 0 at top, clockwise
  const gapHalf = 0.62;
  let ring = 0;
  if (Math.abs(angle) > gapHalf) {
    ring = clamp01(thickness / 2 - Math.abs(dist - r) + 0.5);
  } else {
    // feather the gap edges
    const edge = clamp01((Math.abs(angle) - gapHalf) * r / 1.5 + 0.5);
    ring = clamp01(thickness / 2 - Math.abs(dist - r) + 0.5) * edge;
  }
  const barLen = r * 1.18;
  const barDist = segmentDistance(x, y, cx, cy - barLen, cx, cy - r * 0.1);
  const bar = clamp01(thickness / 2 - barDist + 0.5);
  return Math.max(ring, bar);
}

function render(size, { background, color, scale = 1, radiusFactor = 0.22 }) {
  const rgba = Buffer.alloc(size * size * 4);
  const [br, bgc, bb] = background ?? [0, 0, 0];
  const [cr, cg, cb] = color;
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const i = (y * size + x) * 4;
      const bgCov = background ? roundedRectCoverage(x + 0.5, y + 0.5, size, size * radiusFactor) : 0;
      const symCov = powerCoverage(x + 0.5, y + 0.5, size, scale);
      const alpha = Math.max(bgCov, symCov);
      if (alpha <= 0) continue;
      const symOver = symCov;
      const r = cr * symOver + br * bgCov * (1 - symOver);
      const g = cg * symOver + bgc * bgCov * (1 - symOver);
      const b = cb * symOver + bb * bgCov * (1 - symOver);
      rgba[i] = Math.round(r);
      rgba[i + 1] = Math.round(g);
      rgba[i + 2] = Math.round(b);
      rgba[i + 3] = Math.round(alpha * 255);
    }
  }
  return encodePng(size, size, rgba);
}

writeFileSync(
  join(outDir, "icon-source.png"),
  render(1024, { background: [15, 17, 21], color: [96, 165, 250] })
);

const trayColors = {
  gray: [156, 163, 175],
  amber: [245, 158, 11],
  green: [34, 197, 94],
  red: [239, 68, 68],
};
for (const [name, color] of Object.entries(trayColors)) {
  writeFileSync(
    join(outDir, `tray-${name}.png`),
    render(32, { background: null, color, scale: 1.15 })
  );
}

console.log("icons written to", outDir);
