# Linux Install Locations

This document defines where a LarvaPHP release is installed on Linux, which
paths are configuration versus runtime state, and how to upgrade or roll back
safely.

LarvaPHP itself does not hard-code an install prefix: `--root`, `--cert`,
`--acme-dir`, and the other flags accept any path. The layout below is the
**recommended FHS layout** used by the shipped systemd units and packaging.

## 1. Canonical layout (FHS)

```text
/usr/bin/larva-php                                  release binary
/etc/larva-php/<instance>.env                       per-instance configuration
/etc/larva-php/larva-php.env.example                configuration template
/etc/systemd/system/larva-php.service               standalone service
/etc/systemd/system/larva-php@.service              template service
/etc/systemd/system/larva-php-cert-renew@.service   ACME renew helper
/etc/systemd/system/larva-php-cert-renew@.timer     weekly renew timer
/etc/tmpfiles.d/larva-php.conf                      runtime/state directories

/var/larvaphp/www/                                  web UI / static document root
/var/larvaphp/resources/                            docs and shared assets
/var/larvaphp/data/                                 persistent state (panel DB, uploads)
/var/larvaphp/cache/                                disposable caches
/var/larvaphp/log/                                  optional file logs
/var/larvaphp/backups/                              release/config backups

/var/lib/larva-php/tls/                             default certificate directory
/var/lib/larva-php/acme/                            default ACME state directory
/var/log/larva-php/                                 default log directory
/run/larva-php/                                     runtime socket/state directory
```

| Kind | Path | Notes |
| --- | --- | --- |
| Executable | `/usr/bin/larva-php` | Must be executable by the service user. |
| Configuration | `/etc/larva-php/` | One `<instance>.env` per `larva-php@<instance>` service. |
| Units | `/etc/systemd/system/` | Real files, not symlinks into another prefix. |
| Resources / web UI | `/var/larvaphp/` | Survives reinstalls and source-checkout deletion. |
| TLS material | `/var/lib/larva-php/tls/` | Default; production apps may override with `--cert`/`--key`. |
| Logs | journald | File logs are optional under `/var/larvaphp/log/`. |

### What must not be used as install storage

Do not keep any of the following inside a source checkout, a home directory, or
`target/`:

- the release binary,
- systemd units or environment files,
- TLS certificates and ACME state,
- the control-panel database or user uploads,
- the web UI assets.

Those locations are temporary and can be deleted during cleanup or a rebuild.

## 2. Install from a release build

```bash
# 1. Binary
sudo install -o root -g root -m 0755 target/release/larva-php /usr/bin/larva-php

# 2. Configuration
sudo install -d -m 0755 /etc/larva-php
sudo install -m 0644 deploy/systemd/larva-php.env.example \
  /etc/larva-php/larva-php.env

# 3. Units
sudo install -m 0644 deploy/systemd/larva-php.service \
  deploy/systemd/larva-php@.service \
  deploy/systemd/larva-php-cert-renew@.service \
  deploy/systemd/larva-php-cert-renew@.timer \
  /etc/systemd/system/

# 4. Runtime/state directories
sudo install -m 0644 deploy/systemd/larva-php-tmpfiles.conf \
  /etc/tmpfiles.d/larva-php.conf
sudo systemd-tmpfiles --create /etc/tmpfiles.d/larva-php.conf

# 5. Enable
sudo systemctl daemon-reload
sudo systemctl enable --now larva-php
```

For a named instance (for example `blog`):

```bash
sudo cp /etc/larva-php/larva-php.env /etc/larva-php/blog.env
sudo systemctl enable --now larva-php@blog
sudo systemctl enable --now larva-php-cert-renew@blog.timer
```

`larva-php@blog` reads `/etc/larva-php/blog.env` and uses the same
`/usr/bin/larva-php` binary. The renewal timer restarts the instance weekly so
`--lets-encrypt` can refresh the certificate.

## 3. Permissions

```bash
# Binary and units
sudo chown root:root /usr/bin/larva-php
sudo chmod 0755 /usr/bin/larva-php
sudo chmod 0644 /etc/systemd/system/larva-php*.service

# Configuration may contain secrets
sudo chown root:root /etc/larva-php/*.env
sudo chmod 0640 /etc/larva-php/*.env

# Data, cache, logs, backups are not world-readable by default
sudo chmod 0750 /var/larvaphp/{data,cache,log,backups}

# Public resources and the web UI root stay readable
sudo chmod 0755 /var/larvaphp/resources /var/larvaphp/www
```

Adjust the owner of `/var/larvaphp/data` and `/var/larvaphp/log` when the web
UI or panel runs as a non-root user.

## 4. Alternative: single-prefix layout (`/usr/local/larvaphp`)

Some hosts prefer to keep everything under one prefix instead of the FHS
layout. This is supported; the binary and units only care about the paths you
pass them.

```text
/usr/local/larvaphp/bin/larva-php
/usr/local/larvaphp/etc/larva-php/<instance>.env
/usr/local/larvaphp/systemd/larva-php*.service
/usr/local/larvaphp/etc/tmpfiles.d/larva-php.conf
/usr/local/larvaphp/share/doc/larva-php/
/usr/local/larvaphp/backups/
```

With this layout, the standard paths can be symlinks into the prefix:

```bash
sudo ln -sfn /usr/local/larvaphp/bin/larva-php /usr/local/bin/larva-php
sudo ln -sfn /usr/local/larvaphp/etc/larva-php /etc/larva-php
sudo ln -sfn /usr/local/larvaphp/systemd/larva-php.service \
  /etc/systemd/system/larva-php.service
sudo ln -sfn /usr/local/larvaphp/etc/tmpfiles.d/larva-php.conf \
  /etc/tmpfiles.d/larva-php.conf
```

The systemd `ExecStart` must then point at the prefix binary:

```ini
ExecStart=/usr/local/larvaphp/bin/larva-php \
    --root ${LARVA_ROOT} \
    --addr ${LARVA_ADDR} \
    --workers ${LARVA_WORKERS} \
    --embedded
```

> The single-prefix layout is deprecated in favour of FHS. It remains useful
> for existing hosts and rollback snapshots. Do not mix the two layouts: a unit
> either starts `/usr/bin/larva-php` or the prefix binary, not both.

## 5. Upgrade and rollback

Always back up the binary, configuration, units, and override files before
replacing anything.

```bash
STAMP=$(date +%Y%m%d-%H%M%S)
B=/var/larvaphp/backups/$STAMP
sudo install -d -m 0750 "$B"/{bin,etc,systemd,tmpfiles}

sudo cp -a /usr/bin/larva-php                         "$B/bin/larva-php"
sudo cp -a /etc/larva-php/.                           "$B/etc/"
sudo cp -a /etc/tmpfiles.d/larva-php.conf             "$B/tmpfiles/"
sudo cp -a /etc/systemd/system/larva-php.service      "$B/systemd/" 2>/dev/null || true
sudo cp -a /etc/systemd/system/larva-php@.service     "$B/systemd/" 2>/dev/null || true
sudo cp -a /etc/systemd/system/larva-php@*.service.d  "$B/systemd/" 2>/dev/null || true
sudo sh -c "cd '$B' && find . -type f -print0 | xargs -0 md5sum" > "$B/MANIFEST.md5"
echo "$STAMP" | sudo tee /var/larvaphp/backups/LATEST >/dev/null

# Install the new build
sudo install -o root -g root -m 0755 target/release/larva-php /usr/bin/larva-php
sudo systemctl daemon-reload
sudo systemctl restart larva-php@<instance>

# Verify
systemctl is-active larva-php@<instance>
curl -sSI --http2 https://<host>/ | head -5
journalctl -u larva-php@<instance> -n 30 --no-pager
```

Rollback:

```bash
B=/var/larvaphp/backups/<STAMP>
sudo install -o root -g root -m 0755 "$B/bin/larva-php" /usr/bin/larva-php
sudo cp -a "$B/etc/." /etc/larva-php/
sudo cp -a "$B/tmpfiles/." /etc/tmpfiles.d/
sudo systemctl daemon-reload
sudo systemctl restart larva-php@<instance>
```

## 6. Moving from a legacy prefix to FHS

The runtime does not need the source checkout. To migrate an existing
`/usr/local/larvaphp` host to the canonical layout:

```bash
# 1. Keep a rollback snapshot
STAMP=$(date +%Y%m%d-%H%M%S)
sudo install -d -m 0750 /var/larvaphp/backups/$STAMP
sudo cp -a /usr/local/larvaphp/bin/larva-php /var/larvaphp/backups/$STAMP/
sudo cp -a /usr/local/larvaphp/etc/larva-php /var/larvaphp/backups/$STAMP/etc-larva-php

# 2. Binary and config
sudo install -o root -g root -m 0755 \
  /usr/local/larvaphp/bin/larva-php /usr/bin/larva-php
sudo install -d -m 0755 /etc/larva-php
sudo cp -a /usr/local/larvaphp/etc/larva-php/. /etc/larva-php/

# 3. Units and drop-ins (copy, then patch /usr/local/larvaphp/bin to /usr/bin)
sudo cp -a /usr/local/larvaphp/systemd/. /etc/systemd/system/
sudo sed -i 's#/usr/local/larvaphp/bin/larva-php#/usr/bin/larva-php#g' \
  /etc/systemd/system/larva-php.service \
  /etc/systemd/system/larva-php@.service

# Instance drop-in, if present
if [ -d "/usr/local/larvaphp/etc/systemd/system/larva-php@<instance>.service.d" ]; then
  sudo install -d -m 0755 \
    "/etc/systemd/system/larva-php@<instance>.service.d"
  sudo sed 's#/usr/local/larvaphp/bin/larva-php#/usr/bin/larva-php#g' \
    "/usr/local/larvaphp/etc/systemd/system/larva-php@<instance>.service.d/override.conf" \
    | sudo tee "/etc/systemd/system/larva-php@<instance>.service.d/override.conf" >/dev/null
fi

# 4. Reload and restart
sudo systemctl daemon-reload
sudo systemctl restart larva-php@<instance>

# 5. Verify no runtime dependency on the old prefix
PID=$(systemctl show -p MainPID --value larva-php@<instance>)
readlink -f /proc/$PID/exe          # /usr/bin/larva-php
grep /usr/local/larvaphp /proc/$PID/maps || echo "no prefix mappings"
```

After verification, `/usr/local/larvaphp` can be kept as a rollback snapshot or
removed.

## 7. HTTP/3 note

HTTP/3 is opt-in with `--http3`. The shipped units do not enable it by default.
If HTTP/3 was previously advertised through `Alt-Svc`, browsers may keep a
cached entry for `ma=86400`. When disabling HTTP/3, either wait for the cache to
expire or reject UDP/443 temporarily so clients fall back to TCP immediately:

```bash
nft add table inet larvaphp_h3_off
nft add chain inet larvaphp_h3_off input \
  '{ type filter hook input priority -5; policy accept; }'
nft add rule inet larvaphp_h3_off input \
  meta nfproto ipv4 udp dport 443 reject with icmp type port-unreachable
nft add rule inet larvaphp_h3_off input \
  meta nfproto ipv6 udp dport 443 reject with icmpv6 type port-unreachable
```

Remove the table once the cached entries have expired:

```bash
nft delete table inet larvaphp_h3_off
```

## 8. Quick verification checklist

```bash
/usr/bin/larva-php --version
systemctl is-active larva-php@<instance>
systemctl show -p ExecStart --no-pager larva-php@<instance>
curl -sSI --http2 https://<host>/ | grep -iE 'HTTP/|server:|alt-svc'
journalctl -u larva-php@<instance> -n 50 --no-pager
```

Expected:

- the binary reports a version,
- the unit is `active`,
- `ExecStart` points at the installed binary,
- HTTP/1.1 and HTTP/2 both return `200`,
- `alt-svc` is absent unless `--http3` was explicitly enabled.
