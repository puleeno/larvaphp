# Virtual Host Templates (OpenLiteSpeed-compatible)

LarvaPHP supports OpenLiteSpeed-style virtual host templates with variable substitution
(`$VH_NAME`, `$VH_ROOT`, `$DOC_ROOT`, `$SERVER_ROOT`, `$LISTEN_ADDR`).

Like the rest of the configuration system, this follows the **Strategy + Adapter**
pattern: each template syntax has its own adapter that maps the native template
format to LarvaPHP's internal `TemplateConfig`.

## Architecture

```
template file (.conf)  ──►  VHostTemplate adapter  ──►  TemplateConfig
                               (Strategy)
        openlitespeed  │   apache  │   nginx  │   caddy
```

- `VHostTemplate` — trait (interface). One implementation per template syntax.
- `TemplateLoader` — dispatches to the correct adapter by format name (like `ConfigLoader`).
- `TemplateConfig` — canonical internal structure (Flyweight + Adapter target).
- `TemplateConfigBuilder` — Builder pattern for programmatic construction.
- `register_template_config` / `get_template_config` — global registry.

## Template Variables

| Variable | Description |
|----------|-------------|
| `$VH_NAME` | Virtual host name / primary domain |
| `$VH_ROOT` | Virtual host root directory |
| `$DOC_ROOT` | Document root directory |
| `$SERVER_ROOT` | LarvaPHP install/server root |
| `$LISTEN_ADDR` | Listen address (host:port) |

Variables are substituted both in top-level directives and inside named blocks
(`virtualHostConfig { ... }`, `context / { ... }`, etc.).

## Supported Template Formats

### OpenLiteSpeed format (`openlitespeed`)

OpenLiteSpeed-style `.conf` files with directives and blocks:

```conf
vhRoot $SERVER_ROOT/$VH_NAME/
configFile $SERVER_ROOT/conf/vhosts/$VH_NAME/vhconf.conf
allowSymbolLink 1
enableScript 1
restrained 1

virtualHostConfig {
  enableGzip 1
  docRoot $DOC_ROOT/

  index {
    useServer 0
    autoIndex 0
    indexFiles index.php index.html
  }

  rewrite {
    enable 1
    logLevel 0
  }

  accessControl {
    allow *
  }
}

accessLog $VH_ROOT/logs/$VH_NAME.access.log {
  keepDays 30
  rollingSize 100M
}

context / {
  allowBrowse 1
  location $DOC_ROOT/
  rewrite {
    RewriteFile .htaccess
  }
}
```

### Built-in template files

Located in `openlitespeed-master/dist/conf/templates/`:

| Template | Use case |
|----------|----------|
| `default.conf` | General-purpose virtual host |
| `php.conf` | PHP applications (WordPress, Laravel, etc.) |
| `static.conf` | Static assets (CSS, JS, images) |

## Usage

```rust
use larva_php::vhost_template::{TemplateLoader, TemplateConfigBuilder};

let loader = TemplateLoader::default();

let config = TemplateConfigBuilder::new()
    .name("php")
    .vh_name("example.com")
    .vh_root("/var/www/example.com")
    .doc_root("/var/www/example.com/public")
    .listen_addr("0.0.0.0:80")
    .alias("www.example.com")
    .directive("enableGzip", "1")
    .build();

let template_config = loader.load_file(
    "openlitespeed",
    "dist/conf/templates/php.conf",
    &config,
)?;
```

### Programmatic construction (no template file)

```rust
use larva_php::vhost_template::TemplateConfigBuilder;

let config = TemplateConfigBuilder::new()
    .name("default")
    .vh_name("localhost")
    .vh_root("./www")
    .doc_root("./www/html")
    .listen_addr("0.0.0.0:8000")
    .block("virtualHostConfig", "enableGzip 1\ndocRoot $DOC_ROOT/")
    .build();
```

### Register custom template adapter

```rust
use larva_php::vhost_template::{TemplateLoader, VHostTemplate};

let mut loader = TemplateLoader::default();
loader.register("apache", Box::new(MyApacheTemplateAdapter));
let config = loader.parse("apache", source, &template_config)?;
```

## Global Registry

Template configs can be registered and looked up globally (Singleton-like):

```rust
use larva_php::vhost_template::{register_template_config, get_template_config};
use std::sync::Arc;

let config = Arc::new(TemplateConfigBuilder::new()
    .name("php")
    .vh_name("mysite.local")
    .build());

register_template_config("mysite", config.clone());
let got = get_template_config("mysite").unwrap();
```

## Design Patterns Used

| Pattern | Role |
|---------|------|
| Strategy | `VHostTemplate` trait — one adapter per template syntax |
| Adapter | Each adapter maps native template format to `TemplateConfig` |
| Builder | `TemplateConfigBuilder` — step-by-step construction |
| Flyweight | `Arc`-shared `TemplateConfig` across servers/workers |
| Registry | Global `DashMap` of named template configs |

## See Also

- [`configuration.md`](configuration.md) — Server config formats (CLI, Apache, Nginx, Caddy)
- [`multi-vhost.md`](multi-vhost.md) — Multi-tenant virtual hosts & per-vhost lazy features
