import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// Tiny synthetic MaxMind DB: one IPv6 search node, both branches point to
// record 17 (one node + the 16-byte separator). No third-party data or IPs.
function encode(value) {
  if (typeof value === "string") {
    const bytes = Buffer.from(value);
    if (bytes.length >= 29) throw Error("fixture string too long");
    return [0x40 + bytes.length, ...bytes];
  }
  if (typeof value === "number") return [0xa1, value];
  if (Array.isArray(value)) return [value.length, 4, ...value.flatMap(encode)];
  return [0xe0 + Object.keys(value).length, ...Object.entries(value).flat(1).flatMap(encode)];
}

export function databases(t, major = 2) {
  const dir = mkdtempSync(join(tmpdir(), "recado-mmdb-"));
  t.after(() => rmSync(dir, { recursive: true }));
  function write(type, record) {
    const path = join(dir, type + ".mmdb");
    writeFileSync(
      path,
      Buffer.from([
        0,
        0,
        17,
        0,
        0,
        17,
        ...Buffer.alloc(16),
        ...encode(record),
        0xab,
        0xcd,
        0xef,
        ...Buffer.from("MaxMind.com"),
        ...encode({
          binary_format_major_version: major,
          binary_format_minor_version: 0,
          build_epoch: 1,
          database_type: type,
          description: { en: "fixture" },
          ip_version: 6,
          languages: ["en"],
          node_count: 1,
          record_size: 24,
        }),
      ]),
    );
    return path;
  }
  return {
    RECADO_GEOIP_DATABASE: write("GeoLite2-City", {
      country: { names: { en: "China", "zh-CN": "中国" } },
      subdivisions: [{ names: { "zh-CN": "浙江" } }],
      city: { names: { en: "Hangzhou" } },
    }),
    RECADO_ISP_DATABASE: write("GeoIP2-ISP", { isp: "Example ISP" }),
  };
}
