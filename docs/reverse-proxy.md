# Reverse proxy

LarvaPHP can route requests to another local HTTP service based on the request
`Host` header. A route can require a login that is validated against an
existing WordPress installation, which makes it possible to expose an internal
tool on its own subdomain without creating a second set of credentials.

```
browser ──TLS──▶ LarvaPHP ──HTTP──▶ 127.0.0.1:2095
     │                │
     │                └─ auth gate (signed cookie)
     └─ WordPress admin account ──▶ wp_authenticate()
```

## Quick start

```bash
larva-php \
  --root /var/www/site \
  --addr 0.0.0.0:443 \
  --tls --lets-encrypt \
  --acme-email admin@example.com \
  --acme-domains example.com,www.example.com,agents.example.com \
  --acme-dir /var/lib/larva-php/letsencrypt \
  --acme-challenge-dir /var/www/site/.well-known/acme-challenge \
  --proxy agents.example.com=http://127.0.0.1:2095 \
  --proxy-auth agents.example.com \
  --proxy-auth-wp-root /var/www/site \
  --proxy-auth-secret-file /etc/larva-php/agents-auth.secret
```

| Flag | Meaning |
|------|---------|
| `--proxy DOMAIN=URL` | Proxy `DOMAIN` to `URL`. Repeat for several routes. |
| `--proxy-auth DOMAIN` | Require login on a route. Repeat for several hosts. |
| `--proxy-auth-wp-root DIR` | Directory containing `wp-load.php`. Defaults to `--root`. |
| `--proxy-auth-secret-file FILE` | HMAC key used to sign session cookies. Created with mode `0600` if missing. |
| `--proxy-auth-session-hours N` | Session lifetime (default `12`). |

The feature is compiled with the `proxy` feature (enabled by default).

## Authentication

The login form is served by LarvaPHP at `/_larva/login`. It posts to the same
path and LarvaPHP invokes a small PHP bootstrap script through the PHP CLI:

1. `require wp-load.php` (so `wp-config.php`, the database, and plugins are
   loaded exactly as WordPress would load them).
2. `wp_authenticate($login, $password)` — supports WordPress' current bcrypt
   (`$wp$2y$…`) hashes, legacy phpass hashes, and plugins that hook
   authentication.
3. `user_can($user, 'manage_options')` — only administrators are allowed.
4. The script prints one JSON object on stdout; everything WordPress printed is
   discarded.

Credentials are written to the validator over stdin, never through the command
line, and the validator file lives in a private temporary directory (mode
`0600`), not under a document root. Set `LARVA_PHP_CLI` if `php` is not on
`PATH`.

On success LarvaPHP sets a stateless session cookie:

```
larva_proxy_session=v1.<user>.<expires>.<hmac>; Path=/; HttpOnly; Secure; SameSite=Lax
```

The HMAC key comes from `--proxy-auth-secret-file`. The cookie carries no
server-side state, so concurrent requests cannot mix sessions. Rotating the
secret invalidates every session. Without a secret file, a random key is
generated at startup and sessions end on restart.

Failed logins are limited to 10 attempts per IP per 5 minutes. `/_larva/logout`
clears the cookie.

### Unauthenticated requests

- Browser requests receive `302` to `/_larva/login?redirect_to=…`.
- `/api/*` requests and non-GET methods receive `401` with a JSON body so an
  `EventSource` or `fetch` caller fails cleanly instead of receiving HTML.
- `redirect_to` is restricted to same-host absolute paths; `//host`, `/\host`,
  and control characters fall back to `/`.

## Forwarding

- The path and query string are preserved. An upstream with a path prefix
  (`http://127.0.0.1:2095/base`) is supported.
- `Host` is set to the public host so upstream absolute redirects stay correct.
- `X-Forwarded-For`, `X-Forwarded-Proto`, `X-Forwarded-Host`, `X-Real-IP`, and
  `X-Larva-User` are set by LarvaPHP. Inbound forwarding headers are ignored, so
  clients cannot spoof their address.
- The session cookie, `Authorization`, hop-by-hop headers, and `Content-Length`
  are **not** forwarded. The upstream never sees WordPress or LarvaPHP cookies.
- Responses are streamed, so Server-Sent Events (`text/event-stream`) and large
  downloads are not buffered. Responses keep the upstream status, headers, and
  body; hop-by-hop headers are removed.
- `Upgrade: websocket` is currently rejected with `501`.

HTTP/3 uses a buffered request/response model internally. Proxied responses on
that path are collected with a 60-second cap, which is fine for normal API
calls but not for long-lived streams. HTTP/3 is off by default.

## WordPress requirements

- `wp-load.php` must be readable by the LarvaPHP service user.
- The WordPress database must be reachable with the credentials in
  `wp-config.php`.
- The account must have `manage_options` (normally: Administrator role).
- PHP CLI must be installed. The same PHP version used by the site is
  recommended.

## Deployment notes

- Add the new host to `--acme-domains`. LarvaPHP reissues the certificate when a
  configured name is missing from the existing certificate's SANs, so adding a
  subdomain no longer requires deleting the certificate directory by hand.
- Create the secret file outside the document root, for example
  `/etc/larva-php/agents-auth.secret`, and let the service user own it.
- Keep the upstream bound to loopback (`127.0.0.1:2095`) so it is only reachable
  through LarvaPHP.
- The site's own WordPress cookies are host-only for the WordPress domain. The
  proxy session is host-only for the proxy subdomain; the two do not overlap.

## Tests

`cargo test -p larva-php --lib --features tls,acme proxy::`

The suite covers token signing/expiry/tampering, cookie parsing across split
header fields, redirect sanitisation, rate limiting, header scrubbing, host
matching, spec validation, live forwarding, and 16 concurrent requests that
assert bodies are not mixed.
