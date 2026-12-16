import { createServer } from "node:http";
import { createHash, generateKeyPairSync, randomUUID, sign } from "node:crypto";
import { once } from "node:events";

// Loopback-only fixture. No production sign-in path or test bypass in Recado.
export async function startProvider({ publicClient = false, pkce = true, aud, azp } = {}) {
  function signingKey() {
    const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
    const key = { ...publicKey.export({ format: "jwk" }), use: "sig", alg: "RS256", kid: randomUUID() };
    return { privateKey, key };
  }
  let { privateKey, key } = signingKey();
  let keyRequests = 0;
  let keysAvailable = true;
  const codes = new Map();
  const encode = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");
  let issuer;
  const server = createServer(async (req, res) => {
    const u = new URL(req.url, issuer);
    const json = (obj, code = 200) => {
      res.writeHead(code, { "content-type": "application/json" });
      res.end(JSON.stringify(obj));
    };
    switch (u.pathname) {
      case "/.well-known/openid-configuration":
        return json({
          issuer,
          authorization_endpoint: issuer + "/authorize",
          token_endpoint: issuer + "/token",
          jwks_uri: issuer + "/keys",
          response_types_supported: ["code"],
          token_endpoint_auth_methods_supported: [publicClient ? "none" : "client_secret_basic"],
          ...(pkce ? { code_challenge_methods_supported: ["S256"] } : {}),
          subject_types_supported: ["public"],
          id_token_signing_alg_values_supported: ["RS256"],
        });
      case "/keys":
        keyRequests++;
        if (!keysAvailable) return json({ error: "unavailable" }, 503);
        return json({ keys: [key] });
      case "/authorize": {
        const params = Object.fromEntries(u.searchParams);
        if (
          !params.nonce ||
          !params.state ||
          (pkce
            ? !params.code_challenge || params.code_challenge_method !== "S256"
            : u.searchParams.has("code_challenge") ||
              u.searchParams.has("code_challenge_method")) ||
          u.searchParams.has("client_secret") ||
          params.response_type !== "code" ||
          params.client_id !== "recado-test" ||
          !params.redirect_uri.startsWith("http://127.0.0.1:")
        )
          return json({ error: "invalid_request" }, 400);
        const code = randomUUID();
        codes.set(code, params);
        const url = new URL(params.redirect_uri);
        url.searchParams.set("state", params.state);
        url.searchParams.set("code", code);
        res.writeHead(302, { location: url.href });
        return res.end();
      }
      case "/token": {
        let body = "";
        for await (const part of req) body += part;
        const form = new URLSearchParams(body);
        const { code, code_verifier, redirect_uri } = Object.fromEntries(form);
        const p = codes.get(code);
        codes.delete(code);
        if (
          !p ||
          redirect_uri !== p.redirect_uri ||
          (pkce
            ? !code_verifier ||
              createHash("sha256").update(code_verifier).digest("base64url") !== p.code_challenge
            : form.has("code_verifier")) ||
          form.has("client_secret") ||
          (publicClient
            ? req.headers.authorization !== undefined || form.get("client_id") !== p.client_id
            : req.headers.authorization !==
              "Basic " + Buffer.from("recado-test:fixture").toString("base64"))
        )
          return json({ error: "invalid_grant" }, 400);
        const now = Math.floor(Date.now() / 1000);
        const sub = p.person ?? "alice";
        const claims = {
          iss: issuer,
          aud: aud ?? p.client_id,
          azp,
          sub,
          name: sub,
          nonce: p.nonce,
          groups: sub === "alice" ? ["creators"] : [],
          exp: now + 300,
          iat: now,
        };
        if (p.bad === "nonce") claims.nonce = "invalid";
        if (p.bad === "issuer") claims.iss = "https://bad.example";
        if (p.bad === "expiry") claims.exp = now - 600;
        if (p.bad === "audience") claims.aud = "different";
        const message = encode({ alg: "RS256", kid: key.kid, typ: "JWT" }) + "." + encode(claims);
        const signature = sign("sha256", Buffer.from(message), privateKey);
        if (p.bad === "signature") signature[0] ^= 1;
        return json({
          access_token: "never-send-to-browser",
          token_type: "Bearer",
          id_token: message + "." + signature.toString("base64url"),
        });
      }
      default:
        return json({ error: "unknown" }, 404);
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  issuer = "http://127.0.0.1:" + server.address().port;
  return {
    issuer,
    rotate() {
      ({ privateKey, key } = signingKey());
    },
    disableKeys() {
      keysAvailable = false;
    },
    get keyRequests() {
      return keyRequests;
    },
    close() {
      server.closeAllConnections();
      server.close();
    },
  };
}
