# Reverse proxy

LarvaPHP can route requests to another local HTTP service based on the request
`Host` header (like Caddy's `reverse_proxy` or nginx `server_name`). This makes
it possible to expose an internal tool on its own subdomain while keeping the
site and TLS certificate management in one place.

```
browser ──TLS──▶ LarvaPHP ──HTTP──▶ 127.0.0.1:2095
```

Authentication is **not** implemented by LarvaPHP. Proxied applications own
their login, session cookies, and API credentials; LarvaPHP forwards cookies and
`Authorization` headers unchanged.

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
  --proxy agents.example.com=http://127.0.0.1:2095
```

| Flag | Meaning |
|------|---------|
| `--proxy DOMAIN=URL` | Proxy `DOMAIN` to `URL`. Repeat for several routes. |
| `--proxy-file PATH` | Route file to merge with `--proxy` (default: `<exe dir>/config/proxy-routes`). |

The feature is compiled with the `proxy` feature (enabled by default).

## Route file and panel GUI

Besides the command line, routes are read from a route file — one
`DOMAIN=URL` per line, `#` starts a comment:

```
# <exe dir>/config/proxy-routes
agents.example.com=http://127.0.0.1:2095
app.example.com=http://127.0.0.1:3000
```

The web panel manages the same routes from its **Reverse Proxy** page
(create / edit / delete / enable). Every change is mirrored to the route
file, and the server watches the file, so edits reach the live router
within a couple of seconds — no service restart. CLI `--proxy` routes are
merged on every reload and always stay active.

The panel owns the route file: hand-edited lines may be replaced on the
next GUI change. Keep manual routes in `--proxy` (or the service launch
arguments) if they must survive GUI edits.

Matching happens **before** virtual-host selection on the HTTP/1.1 + HTTP/2
path, so a proxied domain wins even when a website with the same domain
exists in the panel (Caddy `reverse_proxy` semantics). ACME HTTP-01
challenge paths are never proxied. The HTTP/3 path keeps using the
`--proxy` routes only.

## Forwarding

- The path and query string are preserved. An upstream with a path prefix
  (`http://127.0.0.1:2095/base`) is supported.
- `Host` is set to the public host so upstream absolute redirects stay correct.
- `X-Forwarded-For`, `X-Forwarded-Proto`, `X-Forwarded-Host`, and `X-Real-IP`
  are set by LarvaPHP. Inbound forwarding headers are ignored, so clients cannot
  spoof their address.
- Cookies and `Authorization` are forwarded so the upstream application can
  authenticate the client. Hop-by-hop headers and `Content-Length` are removed.
- Responses are streamed, so Server-Sent Events (`text/event-stream`) and large
  downloads are not buffered. Responses keep the upstream status, headers, and
  body; hop-by-hop headers are removed.
- `Upgrade: websocket` is currently rejected with `501`.

HTTP/3 uses a buffered request/response model internally. Proxied responses on
that path are collected with a 60-second cap, which is fine for normal API
calls but not for long-lived streams. HTTP/3 is off by default.

## Deployment notes

- Add the new host to `--acme-domains`. LarvaPHP reissues the certificate when a
  configured name is missing from the existing certificate's SANs, so adding a
  subdomain no longer requires deleting the certificate directory by hand.
- Keep the upstream bound to loopback (`127.0.0.1:2095`) so it is only reachable
  through LarvaPHP.
- Sessions and login pages belong to the upstream app. For the agents dashboard,
  see `agents/daemon/src/auth.rs` in the `nghesachxua.vn` repository.

## Tests

`cargo test -p larva-php --lib --features tls,acme proxy::`

The suite covers host matching, spec validation, header scrubbing (including
cookie/authorization pass-through), live forwarding, and 16 concurrent requests
that assert bodies are not mixed.
