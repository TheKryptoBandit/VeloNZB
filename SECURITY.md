# Security Policy

## Reporting a Vulnerability

If you discover a security vulnerability in **VeloNZB** (such as authentication bypass, path traversal during archive extraction/sorting, command injection in post-processing runners, or credential leakage), please report it privately using **GitHub Security Advisories** ("Report a vulnerability" under the **Security** tab) instead of opening a public issue.

Please include:
- A clear description of the vulnerability and potential impact.
- Minimal reproduction steps or proof-of-concept payload.
- Affected VeloNZB version / commit hash and deployment environment.

## Deployment Security Recommendations

- **Enable authentication** (`require_auth_for_ui = true` with a Web UI account password or trusted reverse-proxy header) whenever VeloNZB is reachable outside a trusted LAN.
- **Reverse-proxy SSO headers** (`trusted_proxy_header`, e.g., `Remote-User` or `X-Auth-Request-User`): **only** enable this when VeloNZB is strictly unreachable directly from client networks and your reverse proxy (Authelia, Authentik, Caddy, Traefik, nginx) strips/overwrites the header on incoming requests. Pair it with `trusted_proxy_users` allowlisting where possible.
- **Prometheus `/metrics`:** Toggle `metrics_require_auth = true` if port `8080` is exposed beyond your monitoring network.
- **TLS / HTTPS:** Terminate TLS at a reverse proxy when accessing VeloNZB remotely; session cookies automatically set the `Secure` attribute when `X-Forwarded-Proto: https` is present.
- **Secrets hygiene:** Keep `config.toml` (which holds Usenet server passwords, `api_key`, `nzb_key`, and `session_secret`) out of backups/repos with lax permissions. Remove exported `sabnzbd.ini` files after migration.
