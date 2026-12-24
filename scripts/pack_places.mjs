// Packs GeoNames' city list into src-tauri/src/places.bin (read by places.rs). Only needed when
// the list changes: `node scripts/pack_places.mjs cities.csv`. The current file was packed from the
// cities.csv inside the reverse_geocoder 4.1.1 crate (columns lat,lon,name,admin1,admin2,cc).
//
// Layout, zlib-compressed: u32 count n; n latitudes (sorted, each minus the one before) and
// n longitudes as i32 in 1e-5 degrees, each block split into its four byte planes; then one line
// per city, "CCName".
import { readFileSync, writeFileSync } from "node:fs";
import { deflateSync } from "node:zlib";

const fields = (line) => [...line.matchAll(/(?:^|,)(?:"((?:[^"]|"")*)"|([^,]*))/g)].map((m) => m[1]?.replaceAll('""', '"') ?? m[2]);
const [header, ...lines] = readFileSync(process.argv[2], "utf8").split(/\r?\n/).filter(Boolean);
const at = Object.fromEntries(fields(header).map((name, i) => [name, i]));
const all = lines.map((line) => {
  const f = fields(line);
  return { lat: Math.round(f[at.lat] * 1e5), lon: Math.round(f[at.lon] * 1e5), label: f[at.cc] + f[at.name] };
});
const cities = all.filter((c) => c.label.length > 2); // two rows have no name
if (cities.some((c) => !Number.isInteger(c.lat) || !Number.isInteger(c.lon) || !/^[A-Z]{2}[^\n]+$/.test(c.label))) throw new Error("Unexpected row in the city list");
cities.sort((a, b) => a.lat - b.lat || a.lon - b.lon);

const n = cities.length;
const planes = (value) => {
  const out = Buffer.alloc(4 * n);
  for (let i = 0; i < n; i++) for (let k = 0; k < 4; k++) out[k * n + i] = (value(i) >> (8 * k)) & 255;
  return out;
};
const count = Buffer.alloc(4);
count.writeUInt32LE(n);
const packed = deflateSync(
  Buffer.concat([count, planes((i) => cities[i].lat - (i ? cities[i - 1].lat : 0)), planes((i) => cities[i].lon), Buffer.from(cities.map((c) => c.label).join("\n"))]),
  { level: 9 },
);
writeFileSync(new URL("../src-tauri/src/places.bin", import.meta.url), packed);
console.log(`${n} cities, ${packed.length} bytes`);
