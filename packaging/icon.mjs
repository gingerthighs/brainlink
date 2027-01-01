// Draws the program icon: three linked nodes. `node packaging/icon.mjs`
import { writeFileSync } from "node:fs";
import { deflateSync } from "node:zlib";

const nodes = [[0.5, 0.27, 0.13], [0.26, 0.68, 0.1], [0.74, 0.68, 0.1]];
const mix = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
const segment = (x, y, [ax, ay], [bx, by]) => {
  const t = Math.max(0, Math.min(1, ((x - ax) * (bx - ax) + (y - ay) * (by - ay)) / ((bx - ax) ** 2 + (by - ay) ** 2)));
  return Math.hypot(x - ax - t * (bx - ax), y - ay - t * (by - ay));
};
function pixel(x, y, px) {
  const edge = (d) => Math.max(0, Math.min(1, 0.5 - d / px));
  const q = [Math.abs(x - 0.5) - 0.26, Math.abs(y - 0.5) - 0.26];
  const box = Math.hypot(Math.max(q[0], 0), Math.max(q[1], 0)) + Math.min(Math.max(...q), 0) - 0.22;
  let color = mix([30, 35, 46], [18, 21, 28], y);
  for (const [a, b] of [[0, 1], [0, 2], [1, 2]]) color = mix(color, [92, 108, 140], edge(segment(x, y, nodes[a], nodes[b]) - 0.022));
  nodes.forEach(([cx, cy, r], i) => (color = mix(color, i ? [126, 166, 255] : [84, 214, 178], edge(Math.hypot(x - cx, y - cy) - r))));
  return [...color.map(Math.round), Math.round(255 * edge(box))];
}
const table = Array.from({ length: 256 }, (_, n) => { for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1; return n >>> 0; });
const crc = (b) => { let c = ~0; for (const v of b) c = table[(c ^ v) & 255] ^ (c >>> 8); return ~c >>> 0; };
const part = (type, data) => {
  const out = Buffer.alloc(data.length + 12);
  out.writeUInt32BE(data.length); out.write(type, 4, "latin1"); data.copy(out, 8);
  out.writeUInt32BE(crc(out.subarray(4, data.length + 8)), data.length + 8);
  return out;
};
function png(size) {
  const raw = Buffer.alloc(size * (size * 4 + 1));
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) raw.set(pixel((x + 0.5) / size, (y + 0.5) / size, 1 / size), y * (size * 4 + 1) + 1 + x * 4);
  const head = Buffer.alloc(13);
  head.writeUInt32BE(size, 0); head.writeUInt32BE(size, 4); head.set([8, 6], 8);
  return Buffer.concat([Buffer.from("\x89PNG\r\n\x1a\n", "latin1"), part("IHDR", head), part("IDAT", deflateSync(raw, { level: 9 })), part("IEND", Buffer.alloc(0))]);
}
const sizes = [16, 24, 32, 48, 64, 256], images = sizes.map(png), dir = Buffer.alloc(6 + 16 * sizes.length);
dir.writeUInt16LE(1, 2); dir.writeUInt16LE(sizes.length, 4);
let at = dir.length;
sizes.forEach((s, i) => {
  const o = 6 + 16 * i;
  dir.set([s & 255, s & 255], o); dir.writeUInt16LE(1, o + 4); dir.writeUInt16LE(32, o + 6);
  dir.writeUInt32LE(images[i].length, o + 8); dir.writeUInt32LE(at, o + 12); at += images[i].length;
});
const out = new URL("../crates/app/assets/", import.meta.url);
writeFileSync(new URL("brainlink.ico", out), Buffer.concat([dir, ...images]));
writeFileSync(new URL("brainlink.png", out), images[5]);
