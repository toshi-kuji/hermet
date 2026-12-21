import { createRemoteJWKSet, jwtVerify } from "jose";

export function verifier(issuer, audience, options) {
  if (typeof issuer !== "string" ||
      !/^https:\/\/[a-z0-9-]+\.cloudflareaccess\.com$/.test(issuer) ||
      typeof audience !== "string" || !audience.trim()) {
    throw new Error("Missing or unexpected Access configuration");
  }
  const keys = createRemoteJWKSet(new URL("/cdn-cgi/access/certs", issuer), {
    timeoutDuration: 3000,
    cacheMaxAge: 600000,
    cooldownDuration: 30000,
    ...options,
  });

  return async function check(headers, inspectPerson) {
    const token = headers.get("Cf-Access-Jwt-Assertion");
    if (!token || token.includes(",")) return "denied";
    try {
      const { payload, protectedHeader } = await jwtVerify(token, keys, {
        algorithms: ["RS256"],
        issuer,
        audience,
        requiredClaims: ["exp", "iat", "type"],
      });
      if (typeof protectedHeader.kid !== "string" || !protectedHeader.kid ||
          payload.type !== "app" || payload.iat > Date.now() / 1000 ||
          payload.exp <= payload.iat) return "denied";
      if (payload.common_name !== undefined || payload.service_token_id !== undefined ||
          (payload.service_token_status !== undefined && payload.service_token_status !== false)) {
        return "service";
      }
      if (typeof payload.sub !== "string" || !payload.sub.trim() ||
          typeof payload.email !== "string" || !payload.email.trim()) return "denied";
      return inspectPerson(payload.sub, payload.email) ? "person" : "denied";
    } catch {
      return "denied";
    }
  };
}
