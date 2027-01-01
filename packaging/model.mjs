// Shrinks the embedding model for the search of the server (531 MB -> 30 MB).
// The result is in Git, so this is only needed to change the model:
//
//   node packaging/model.mjs FOLDER     with tokenizer.json and model.safetensors from
//   https://huggingface.co/minishlab/potion-multilingual-128M
//   revision 73908c3438cf03b6a01bcb9611d62b23d0726f08
//
// Kept: words in Latin script, the first 192 of 256 dimensions (sorted by
// importance), 4 bits per value. Format, little endian:
//   "BLV1", count u32, dims u32,
//   count+1 offsets u32 into the strings, count costs u16 (-score * 2048),
//   count scales f32, count rows of dims/2 bytes, strings sorted by bytes
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const DIMS = 192;
const dir = process.argv[2];
const vocab = JSON.parse(readFileSync(`${dir}/tokenizer.json`, "utf8")).model.vocab;
const model = readFileSync(`${dir}/model.safetensors`);
const start = 8 + Number(model.readBigUInt64LE(0));
const width = (model.length - start) / 4 / vocab.length;
if (width !== 256) throw new Error(`unexpected width ${width}`);

const latin = /^▁?[\p{L}\p{N}\p{M}]+$/u;
const script = /^[\u0000-\u024F\u1E00-\u1EFF\u2581]*$/u;
const words = vocab
  .map(([text, score], row) => ({ text, score, row, bytes: Buffer.from(text) }))
  .filter((w) => w.row > 1 && latin.test(w.text) && script.test(w.text))
  .sort((a, b) => Buffer.compare(a.bytes, b.bytes));

const head = Buffer.alloc(12);
head.write("BLV1");
head.writeUInt32LE(words.length, 4);
head.writeUInt32LE(DIMS, 8);
const offsets = Buffer.alloc(4 * (words.length + 1));
const costs = Buffer.alloc(2 * words.length);
const scales = Buffer.alloc(4 * words.length);
const rows = Buffer.alloc((DIMS / 2) * words.length);
let at = 0;
words.forEach((w, i) => {
  offsets.writeUInt32LE(at, 4 * i);
  at += w.bytes.length;
  costs.writeUInt16LE(Math.round(-w.score * 2048), 2 * i);
  const value = (d) => model.readFloatLE(start + 4 * (w.row * width + d));
  let max = 0;
  for (let d = 0; d < DIMS; d++) max = Math.max(max, Math.abs(value(d)));
  const scale = max / 7 || 1;
  scales.writeFloatLE(scale, 4 * i);
  for (let d = 0; d < DIMS; d += 2) {
    const nibble = (k) => Math.round(value(k) / scale) + 8;
    rows[(i * DIMS + d) / 2] = nibble(d) | (nibble(d + 1) << 4);
  }
});
offsets.writeUInt32LE(at, 4 * words.length);
const out = fileURLToPath(new URL("../crates/server/model/words.bin", import.meta.url));
writeFileSync(out, Buffer.concat([head, offsets, costs, scales, rows, ...words.map((w) => w.bytes)]));
console.log(`${words.length} words`);
