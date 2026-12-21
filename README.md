# LarvaPHP

**LarvaPHP** - A modern PHP application server written in Rust. A port of [FrankenPHP](https://frankenphp.dev) that embeds PHP via the Zend Engine C API and serves PHP applications through a high-performance HTTP server built on [Hyper](https://hyper.rs) and [Tokio](https://tokio.rs).

## Project Structure

```
larva-php/
├── Cargo.toml                      # Workspace root
├── README.md
├── docs/
│   ├── architecture.md             # System architecture
│   ├── multi-vhost.md              # Multi-tenant vhosts & per-vhost lazy features
│   ├── embedded-php.md             # Embedded PHP via C shim (in-process PHP)
│   ├── configuration.md            # Configuration reference
│   ├── api.md                      # Public API documentation
│   ├── hot-reload.md               # Hot reload guide
│   ├── middleware.md               # Middleware & rewrite rules
│   ├── troubleshooting.md          # Known issues & diagnosis (HTTP/2 cookies, login loops)
│   └── examples.md                 # Usage examples
└── crates/
    ├── larva-php/                  # Main crate
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs              # Public API entry point
    │       ├── main.rs             # CLI binary
    │       ├── config.rs           # Server config (Strategy/Builder/Chain of Responsibility)
    │       ├── features.rs         # Per-vhost lazy feature system (Strategy + Registry + Lazy)
    │       ├── server.rs           # Server blocks, VHostRouter & rate limiting
    │       ├── context.rs          # Per-request PHP context
    │       ├── cgi.rs              # CGI variables & path splitting
    │       ├── thread.rs           # PHP thread state machine
    │       ├── worker.rs           # Persistent worker mode
    │       ├── watcher.rs          # File watching & hot reload
    │       ├── errors.rs           # Error types
    │       ├── options.rs          # Configuration options (Builder pattern)
    │       ├── env.rs              # Environment variable management
    │       ├── types.rs            # PHP zval wrappers
    │       ├── metrics.rs          # Prometheus-compatible metrics
    │       ├── scaling.rs          # Auto-scaling
    │       ├── mercure.rs          # Mercure real-time
    │       ├── embed.rs            # Embedded PHP app
    │       ├── cli.rs              # CLI script execution
    │       └── phpinfo.rs          # phpinfo() integration
    ├── larva-php-sys/              # FFI bindings to Zend Engine
    ├── larva-php-caddy/            # Caddy module
    ├── larva-php-panel/            # Web control panel (Axum + SQLite + SPA)
    └── larva-php-extgen/           # Extension generator
```

## Features

![LarvaPHP features](feature.png)

- **PHP 8.2+ support** via Zend Engine C API (embedded, not CGI)
- **High-performance HTTP server** built on Hyper/Tokio
- **Multi-tenant virtual hosts**: one port, many isolated sites selected by `Host` header (Nginx/Apache/LiteSpeed/Caddy-style)
- **Per-vhost lazy features**: each site declares which features it wants (HTTP/3, ACME, embedded, workers, panel); disabled features are never initialized (zero overhead)
- **Multiple config formats**: CLI `--root`/`--vhost`, Apache `<VirtualHost>`, Nginx `server`, Caddyfile site blocks
- **Middleware chain**: Chain of Responsibility pattern for request preprocessing (rewrite, .htaccess-style rules)
- **Rate limiting**: Fixed-window per-IP rate limiter with configurable limits (per vhost)
- **Hot reload**: File watching with debounce and atomic config swap (ArcSwap); panel hot-reloads vhosts
- **Security headers**: `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`
- **Sensitive file protection**: Blocks access to `.env`, `.git/`, `wp-config.php`, etc.
- **Worker mode**: Persistent PHP scripts for reduced overhead
- **Prometheus metrics**: Built-in metrics collection
- **Mercure support**: Real-time updates (optional feature)
- **Reverse proxy**: Host-based routes with streamed responses (SSE) and per-request isolation
- **Caddy module**: Run as a Caddy PHP module

## Quick Start

### Build

**Windows (recommended):** use `build.ps1`, which auto-configures the MSVC
environment (finds Visual Studio via vswhere, enters the x64 dev shell) and runs
cargo with your arguments:

```powershell
.\build.ps1 --release                     # release build
.\build.ps1 --features embedded           # with HTTP/3 + embedded PHP FFI
.\build.ps1 test --lib                    # run tests
```

**Manual (any platform):** ensure the MSVC toolchain is in PATH (run from a
"Developer PowerShell for VS 2022" or set `PATH`/`INCLUDE`/`LIB`), then:

```powershell
cargo build --release
```

### Platform build strategies (Windows / Linux / macOS)

Build-time platform handling uses the **Strategy pattern** in
[`crates/larva-php-sys/build/platform.rs`](crates/larva-php-sys/build/platform.rs).
`build.rs` talks only to the `PlatformBuild` trait; `select()` is the factory
that picks exactly one strategy for the host OS, so platform code never
conflicts or gets mixed together:

| Strategy | Host OS | C bridge | Linking | Embedded PHP |
|----------|---------|----------|---------|--------------|
| `WindowsPlatform` | Windows | `stubs.c` + `larva_embed.c` | `php8.lib`, MSVC libs | supported (`php8.dll`) |
| `LinuxPlatform` | Linux | `stubs.c` + `larva_embed_unix.c` | `libphp.so`, system PHP libs | supported (real Zend SAPI) |
| `MacosPlatform` | macOS | `stubs.c` + `larva_embed_unix.c` | PHP embed library | supported (real Zend SAPI) |

Linux and macOS share the `UnixPlatform` implementation but are distinct
named strategies, so they can diverge later without touching shared code.
The old MSVC-only `+crt-static` flag was removed from
[`.cargo/config.toml`](.cargo/config.toml) for Linux/macOS (it broke host
proc-macro artifacts).

On Linux/macOS the real embed path needs PHP development headers and the PHP
embed library. No no-op PHP stubs are compiled into this release.

See [`docs/build-release-linux.md`](docs/build-release-linux.md) for the full
requirements, environment variables, verification steps and troubleshooting.

```bash
# Debian/Ubuntu (quick start)
sudo apt install -y build-essential cmake clang libclang-dev \
  php8.3-dev php8.3-cli libphp8.3-embed
sudo ln -sf /usr/lib/libphp8.3.so /usr/lib/libphp.so

export PHP_LIB_DIR=/usr/lib
export PHP_EMBED_LIB=php8.3
export PHP_INCLUDES="$(php-config --includes)"
cargo build --release -p larva-php --bin larva-php \
  --features embedded,http3,acme,mercure,tls
cargo test --lib --features embedded,http3,acme,mercure,tls
```

`PHP_LIB_DIR` is embedded in the binary's RUNPATH, so the resulting binary runs
without setting `LD_LIBRARY_PATH`.

To run the all-feature release as a daemon, see
[`docs/linux-daemon-service.md`](docs/linux-daemon-service.md). The canonical
Linux install paths, permissions, upgrades and rollback are documented in
[`docs/linux-install-layout.md`](docs/linux-install-layout.md). Ready-to-use
systemd units and an env template live in
[`deploy/systemd/`](deploy/systemd/).

### Serve a PHP Application

```powershell
# Default (CGI spawn per request)
.\target\release\larva-php.exe --root C:\path\to\php-app --addr 127.0.0.1:8000

# 2-layer fault-isolated runtime (embedded PHP in worker processes, ~10x faster)
.\build.ps1 --release --features embedded
.\target\release\larva-php.exe --root C:\path\to\php-app --workers 4 --addr 127.0.0.1:8000

# Multi-tenant: many isolated sites on one port (Host-based routing)
.\target\release\larva-php.exe `
  --root C:\www\a --server-name a.com `
  --vhost "b.com=C:\www\b;www.b.com" `
  --addr 0.0.0.0:8000

# Per-vhost features (lazy: disabled features never initialize)
.\target\release\larva-php.exe `
  --root C:\www\a --server-name a.com `
  --vhost "api.com=C:\www\api" `
  --vhost-features "api.com=-http3,-acme,-panel" `
  --addr 0.0.0.0:8000

# Run a PHP script directly
.\target\release\larva-php.exe script.php arg1 arg2
```

See [`docs/multi-vhost.md`](docs/multi-vhost.md) for the full multi-tenant
architecture, per-vhost feature system, and configuration formats.

### Transport modes

| Mode | Command | PHP runs in | Speed |
|------|---------|-------------|-------|
| CGI (default) | `--root app` | php-cgi.exe spawn/request | ~85 ms |
| FastCGI | `--features fcgi` | php-cgi -b | ~80 ms (Windows) |
| **2-layer (FFI)** | `--features embedded --workers N` | **worker process (in-process)** | **~8 ms** |

The 2-layer mode is a LiteSpeed-style architecture: the master (Rust/Hyper)
handles HTTP and never runs PHP; N worker child processes each embed PHP via
FFI. A segfault in a worker is isolated and respawned by the master. See
[`docs/runtime-architecture.md`](docs/runtime-architecture.md).

### Test with WordPress

```powershell
.\target\release\larva-php.exe --root C:\Users\Administrator\Projects\wordpress.org --addr 127.0.0.1:9000
# Visit http://127.0.0.1:9000
```

## Configuration

### CLI Options

| Option | Short | Default | Description |
|--------|-------|---------|-------------|
| `--root <DIR>` | `-r` | (required for server mode) | Document root (default vhost) |
| `--server-name <NAME>` | — | `localhost` | Primary domain of default vhost |
| `--vhost <SPEC>` | — | — | Additional vhost `DOMAIN=ROOT[;ALIASES]` (repeatable) |
| `--features <LIST>` | — | `all` | Features for default vhost (`all,-http3` or `http3,acme`) |
| `--vhost-features <SPEC>` | — | — | Per-vhost feature delta `DOMAIN=LIST` (repeatable) |
| `--addr <ADDR>` | `-a` | `127.0.0.1:8000` | Bind address |
| `--workers <N>` | — | `0` | Worker pool size |
| `--http3` / `--embedded` / `--lets-encrypt` / `--panel <PORT>` | — | off | Legacy feature toggles (map to features) |
| `--version` | `-v` | - | Show version |
| `--help` | `-h` | - | Show help |

### Supported Config Formats

LarvaPHP accepts configuration in multiple formats through the Strategy pattern.
For **multi-vhost** (one port, many sites), use `--vhost` / `--vhost-features`
or the `VHostRouter` API:

| Format | Parser | Example |
|--------|--------|---------|
| CLI | `CliParser` | `--root /var/www/html` / `--vhost "b.com=/var/www/b"` |
| Apache | `ApacheParser` | `<VirtualHost *:80><DocumentRoot ...></VirtualHost>` |
| Nginx | `NginxParser` | `server { root /var/www/html; server_name ...; }` |
| Caddy | `CaddyParser` | `example.com { root * /var/www/html }` |

See [`docs/configuration.md`](docs/configuration.md) and
[`docs/multi-vhost.md`](docs/multi-vhost.md) for details.

### Rate Limiting

Fixed-window per-IP rate limiter (default: 60 requests per 60 seconds):

```rust
use larva_php::config::{RateLimitConfig, RateLimiter};

let limiter = RateLimiter::new(RateLimitConfig {
    max_requests: 30,
    window_secs: 60,
});

if limiter.check("192.168.1.1") {
    // allow request
} else {
    // return HTTP 429
}
```

### Reverse Proxy

Route a host to a local service. The proxied application owns its own
authentication; cookies and `Authorization` are forwarded to it:

```bash
larva-php --root /var/www/site \
  --proxy agents.example.com=http://127.0.0.1:2095
```

Proxied responses are streamed (including SSE). See
[`docs/reverse-proxy.md`](docs/reverse-proxy.md) for forwarding and HTTP/3
limitations.

## Hot Reload

LarvaPHP supports hot reloading of configuration and PHP source files using the `notify` crate with debounce coalescing.

```rust
use larva_php::config::hot_reload::HotReloadManager;

let mut mgr = HotReloadManager::new("cli", "/path/to/config", loader.clone());
mgr.watch_dir(PathBuf::from("/path/to/watch"));
mgr.start()?;

// When files change, config is re-parsed and atomically swapped
```

See [`docs/hot-reload.md`](docs/hot-reload.md) for details.

## Middleware & Rewrite

LarvaPHP includes a Chain of Responsibility middleware pipeline for request preprocessing:

```rust
use larva_php::config::{MiddlewareChain, RewriteMiddleware, RewriteRule, RewriteFlag};

// .htaccess-style rewrite rules
let rules = vec![
    RewriteRule::new(r"^/old/(.+)$", "/new/$1", RewriteFlag::Last)?,
    RewriteRule::new(r"^/legacy/(.+)$", "/current/$1", RewriteFlag::Next)?,
];

let mw = RewriteMiddleware::new(rules);
let chain = MiddlewareChain::new().add(Arc::new(mw));
```

See [`docs/middleware.md`](docs/middleware.md) for details.

## Virtual Host Templates

LarvaPHP supports OpenLiteSpeed-style virtual host templates with variable
substitution (`$VH_NAME`, `$VH_ROOT`, `$DOC_ROOT`, `$SERVER_ROOT`,
`$LISTEN_ADDR`). Like the config system, it uses the **Strategy + Adapter**
pattern: one adapter per template syntax, mapped to an internal `TemplateConfig`.

Template files live in `openlitespeed-master/dist/conf/templates/`:

| Template | Use case |
|----------|----------|
| `default.conf` | General-purpose virtual host |
| `php.conf` | PHP applications (WordPress, Laravel, etc.) |
| `static.conf` | Static assets (CSS, JS, images) |

Usage:

```rust
use larva_php::vhost_template::{TemplateLoader, TemplateConfigBuilder};

let loader = TemplateLoader::default();
let config = TemplateConfigBuilder::new()
    .name("php")
    .vh_name("example.com")
    .vh_root("/var/www/example.com")
    .doc_root("/var/www/example.com/public")
    .listen_addr("0.0.0.0:80")
    .build();

let tpl = loader.load_file("openlitespeed", "dist/conf/templates/php.conf", &config)?;
```

See [`docs/virtual-host-templates.md`](docs/virtual-host-templates.md) for the full
reference, including the built-in template files and the global registry.

## Testing

```powershell
cargo test --lib
```

All tests run without requiring a PHP installation (pure Rust unit tests).

## Architecture

See [`docs/architecture.md`](docs/architecture.md) for detailed architecture.

## Troubleshooting

See [`docs/troubleshooting.md`](docs/troubleshooting.md) for known issues and
diagnosis steps, including the HTTP/2 duplicate `Cookie` header bug that caused
WordPress login loops with `reauth=1`.

## Error Pages

See [`docs/error-pages.md`](docs/error-pages.md) for the shared 40x/50x HTML
template, header policy and response coverage.

## License

MIT License. See [LICENSE](LICENSE) for details.

## Related Projects

- [FrankenPHP](https://frankenphp.dev) - The Go-based PHP application server that inspired this port
- [PHP](https://php.net) - The Hypertext Preprocessor language
- [Hyper](https://hyper.rs) - Fast HTTP library for Rust
- [Tokio](https://tokio.rs) - Async runtime for Rust
