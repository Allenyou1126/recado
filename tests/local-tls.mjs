import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";

// Test-only CA and IP-SAN leaf. Never weaken verification in the service.
export function certificates(t) {
  const root = realpathSync(tmpdir());
  const cwd = mkdtempSync(join(root, "recado-fixture-"));
  t.after(() => {
    if (
      dirname(cwd) !== root ||
      !basename(cwd).startsWith("recado-fixture-") ||
      realpathSync(cwd) !== cwd
    )
      throw new Error("Unexpected fixture directory");
    rmSync(cwd, { recursive: true });
  });
  const openssl = (...args) => execFileSync("openssl", args, { cwd, stdio: "pipe" });
  openssl(
    "req",
    "-x509",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:P-256",
    "-nodes",
    "-days",
    "1",
    "-subj",
    "/CN=Recado temporary test CA",
    "-addext",
    "basicConstraints=critical,CA:TRUE",
    "-keyout",
    "ca.key",
    "-out",
    "ca.crt",
  );
  openssl(
    "req",
    "-new",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:P-256",
    "-nodes",
    "-subj",
    "/CN=localhost",
    "-addext",
    "subjectAltName=IP:127.0.0.1,DNS:localhost",
    "-keyout",
    "leaf.key",
    "-out",
    "leaf.csr",
  );
  openssl(
    "x509",
    "-req",
    "-days",
    "1",
    "-in",
    "leaf.csr",
    "-CA",
    "ca.crt",
    "-CAkey",
    "ca.key",
    "-copy_extensions",
    "copy",
    "-out",
    "leaf.crt",
  );
  return {
    key: readFileSync(join(cwd, "leaf.key")),
    cert: readFileSync(join(cwd, "leaf.crt")),
    caFile: join(cwd, "ca.crt"),
  };
}
