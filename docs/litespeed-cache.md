# LiteSpeed Cache (LSCWP) Compatibility

LarvaPHP provides native compatibility with the **LiteSpeed Cache for WordPress (LSCWP)** plugin protocol. This allows WordPress sites running on LarvaPHP to leverage LSCWP's full caching, ESI, and purge features without modification.

## Overview

The implementation follows the **cache-control protocol** spoken by LSCWP and OpenLiteSpeed:

| Header | Purpose |
|--------|---------|
| `X-LiteSpeed-Cache-Control` | Cacheability, TTL, ESI, vary directives |
| `X-LiteSpeed-Tag` | Cache tags for smart purging |
| `X-LiteSpeed-Vary` | Cache differentiation keys |
| `X-LiteSpeed-Purge` | Purge directives (sent by WordPress) |

## Architecture

### Design Patterns Used

| Pattern | Implementation |
|---------|----------------|
| **Strategy** | `CachePolicy` trait with `DefaultPolicy` and `ConfigurablePolicy` |
| **Factory** | `LiteSpeedCacheFactory::create_policy()` |
| **Observer** | `PurgeSink` trait for purge event handling |
| **Builder** | `EsiBlock` fluent API for ESI includes |
| **Decorator** | `CacheControlHeader` decorates responses |
| **Adapter** | `PhpContextAdapter` converts `PhpContext` → `RequestContext` |

### Core Types

```rust
// Cache control directives
pub struct CacheControl {
    pub public: bool,
    pub private: bool,
    pub no_cache: bool,
    pub no_vary: bool,
    pub shared: bool,
    pub forced_public: bool,
    pub forced_cacheable: bool,
    pub ttl: Option<u64>,
    pub vary: Vec<String>,
    pub tags: Vec<String>,
    pub esi_enabled: bool,
    pub stale: bool,
}

// Request context for policy evaluation
pub struct RequestContext {
    pub method: String,
    pub path: String,
    pub query: String,
    pub cookies: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub server_name: String,
    pub server_port: String,
    pub https: String,
    pub is_rest: bool,
    pub is_preview: bool,
    pub is_feed: bool,
    pub is_search: bool,
    pub user_logged_in: bool,
    pub post_password: Option<String>,
    pub post_status: Option<String>,
}
```

## Configuration

Add to your server configuration:

```rust
use larva_php::{ServerConfigBuilder, LitespeedCacheConfig};

let config = ServerConfigBuilder::new()
    .root("/var/www/html")
    .server_name("example.com")
    .litespeed_cache_enabled(true)
    .litespeed_cache_esi(true)
    .litespeed_cache_ttl_pub(3600)        // Public cache TTL (seconds)
    .litespeed_cache_ttl_priv(1800)       // Private cache TTL (logged-in users)
    .litespeed_cache_ttl_frontpage(7200)  // Front page TTL
    .litespeed_cache_ttl_feed(3600)       // Feed TTL
    .litespeed_cache_ttl_rest(3600)       // REST API TTL
    .litespeed_cache_exclude_paths(vec![
        "/wp-admin".into(),
        "/wp-login.php".into(),
        "/wp-json".into(),
        "/cart".into(),
        "/checkout".into(),
        "/my-account".into(),
    ])
    .litespeed_cache_exclude_cookies(vec![
        "wordpress_logged_in_*".into(),
        "woocommerce_items_in_cart".into(),
        "woocommerce_cart_hash".into(),
        "wp_woocommerce_session_*".into(),
        "comment_author_*".into(),
    ])
    .litespeed_cache_exclude_qs(vec![
        "mode".into(),
        "preview".into(),
        "add-to-cart".into(),
        "wc-ajax".into(),
        "rest_route".into(),
    ])
    .litespeed_cache_vary_cookies(vec!["wordpress_logged_in_*".into()])
    .litespeed_cache_vary_headers(vec!["Accept-Language".into(), "Accept-Encoding".into()])
    .build();
```

### Configuration Options

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `enabled` | bool | true | Enable LSCWP protocol |
| `enable_esi` | bool | true | Enable ESI processing |
| `enable_esi_for_non_ls` | bool | true | Render ESI as comments for non-LS servers |
| `cache_ttl_pub` | u64 | 3600 | Public cache TTL (seconds) |
| `cache_ttl_priv` | u64 | 1800 | Private cache TTL |
| `cache_ttl_frontpage` | u64 | 7200 | Front page TTL |
| `cache_ttl_feed` | u64 | 3600 | Feed TTL |
| `cache_ttl_rest` | u64 | 3600 | REST API TTL |
| `exclude_paths` | Vec<String> | See above | Paths to exclude from caching |
| `exclude_cookies` | Vec<String> | See above | Cookies triggering no-cache (supports `*` suffix) |
| `exclude_qs` | Vec<String> | See above | Query params triggering no-cache |
| `exclude_user_agents` | Vec<String> | [] | UA patterns to exclude |
| `force_public_uris` | Vec<String> | [] | URIs forced to public cache |
| `force_cache_uris` | Vec<String> | [] | URIs forced to cache |
| `cache_mobile` | bool | true | Enable mobile caching |
| `mobile_rules` | Vec<String> | [] | Mobile UA regex patterns |
| `vary_cookies` | Vec<String> | `["wordpress_logged_in_*"]` | Vary cookies |
| `vary_headers` | Vec<String> | `["Accept-Language", "Accept-Encoding"]` | Vary headers |

## Cache Policies

### DefaultPolicy

Caches GET/HEAD requests for anonymous users. Excludes:
- Admin paths (`/wp-admin`, `/wp-login.php`, etc.)
- POST requests
- Logged-in users (serves private cache)
- Preview, search, feed pages
- Requests with excluded cookies/query strings

### ConfigurablePolicy

Full configuration-driven policy matching LSCWP behavior:
- Force public/private cache via URI patterns
- Role-based exclusions
- Mobile detection via UA rules
- Custom TTLs per content type
- Cookie/header vary support

## ESI (Edge Side Includes)

### Creating ESI Blocks

```rust
use larva_php::litespeed_cache::EsiBlock;

let block = EsiBlock::new("/widget/recent-posts")
    .ttl(300)
    .private()
    .vary(vec!["cookie".to_string()])
    .control("private,max-age=300");

let html = block.render();
// <esi:include src="/widget/recent-posts" ttl="300" private="1" vary="cookie" control="private,max-age=300"/>
```

### ESI Processor

```rust
use larva_php::litespeed_cache::EsiProcessor;

let processor = EsiProcessor::new(true, true); // enable_esi, enable_for_non_ls

// Process response body
let mut body = String::from(response);
processor.process(&mut body, true); // true = is LiteSpeed server
```

## Purge Handling

### Purge Targets

| Format | Target |
|--------|--------|
| `all` | Purge entire cache |
| `url:/path` | Purge specific URL |
| `tag:post_123` | Purge by tag |
| `post:456` | Purge by post ID |
| `posttype:product` | Purge by post type |
| `category:news` | Purge by category |
| `tag_slug:featured` | Purge by tag slug |
| `esi:block_id` | Purge ESI block |
| `private:key` | Purge private cache |
| `private_all` | Purge all private cache |
| `object` | Purge object cache |
| `ucss` | Purge UCSS cache |

### Handling Purge Requests

```rust
// Automatic via X-LiteSpeed-Purge request header
if let Some(purge_header) = request.headers.get("X-LiteSpeed-Purge") {
    decorator.handle_purge_header(purge_header);
}

// Manual purge
decorator.purge(PurgeTarget::Url("/blog/post-1".to_string()));
decorator.purge_multiple(vec![
    PurgeTarget::Tag("post_123".to_string()),
    PurgeTarget::Post(456),
]);
```

## Vary Management

```rust
use larva_php::litespeed_cache::VaryManager;

let mut vary = VaryManager::new();
vary.add_cookie("wordpress_logged_in_*"); // Supports * wildcard
vary.add_header("Accept-Language");
vary.set_value("currency", "USD");

// Build X-LiteSpeed-Vary header
let vary_header = vary.build_vary_header(&request_context);
// Output: "wordpress_logged_in_=user123,Accept-Language=en-US,currency=USD"

// Build HTTP Vary header
let http_vary = vary.build_http_vary_header();
// Output: "Cookie, Accept-Language"
```

## Tag Management

```rust
use larva_php::litespeed_cache::TagManager;

let mut tags = TagManager::new();
tags.add_post_tag(123);           // post_123
tags.add_term_tag("category", 456); // category_456
tags.add_post_type_tag("product"); // posttype_product
tags.add_home_tag();              // home
tags.add_frontpage_tag();         // frontpage
tags.add_feed_tag();              // feed
tags.add_http_code_tag(200);      // http_200
tags.add_private_tag("user_123"); // private_user_123
tags.add_esi_tag("widget_1");     // esi_widget_1

let tag_header = tags.build_tag_header();
// Output: "post_123,category_456,posttype_product,home,frontpage,feed,http_200,private_user_123,esi_widget_1"
```

## Response Decorator

```rust
use larva_php::litespeed_cache::{CacheControlHeader, ResponseBuilder};

let decorator = CacheControlHeader::new(
    policy,
    vary_manager,
    tag_manager,
    esi_processor,
    purge_sink,
);

// Apply to response
let mut builder = ResponseBuilder::new();
builder.set_status(200);
builder.add_header("content-type", "text/html");
builder.set_body(html_content);

let cache_control = decorator.apply(&php_context, &mut builder);

// Process ESI in body
decorator.process_body(&mut html_content, true);

// Get final response
let response = builder.build();
```

## HTTP/3 (QUIC) Support

The `handle_request_parts` method supports HTTP/3 by accepting raw request parts:

```rust
let (status, headers, body) = server.handle_request_parts(
    "GET",
    "/blog/post-1",
    &[("host".into(), "example.com".into()), ...],
    b"",
)?;
```

## Integration with WordPress

### Required WordPress Setup

1. Install **LiteSpeed Cache** plugin
2. Enable caching in LSCWP settings
3. Ensure `LITESPEED_SERVER_TYPE` is set (or server sends `Server: LiteSpeed` header)

### Automatic Features

- **Cache headers** injected on all PHP responses
- **ESI blocks** processed for fragment caching
- **Smart purging** on post publish/update/delete
- **Vary by cookie** for logged-in users
- **Mobile detection** via UA rules

## Testing

Run the unit tests:

```bash
cargo test -p larva-php litespeed_cache
```

Key test coverage:
- DefaultPolicy: GET/HEAD caching, admin exclusion, logged-in private cache
- ConfigurablePolicy: force public, force cache, mobile rules
- ESI block rendering with all attributes
- Purge header parsing for all target types
- Vary manager cookie/header/value building
- Tag manager tag generation
- PhpContextAdapter conversion
- CacheControl header value formatting

## Performance Notes

- **Zero-copy header injection** - headers added during response building
- **ESI comment fallback** - non-LS servers see ESI as HTML comments
- **In-memory purge log** - replace `MemoryPurgeSink` with Redis/DB for clusters
- **Policy evaluation** - O(1) per request, no external calls

## Migration from OpenLiteSpeed

| OpenLiteSpeed Feature | LarvaPHP Equivalent |
|----------------------|---------------------|
| `X-LiteSpeed-Cache-Control` | ✅ Full support |
| `X-LiteSpeed-Tag` | ✅ Full support |
| `X-LiteSpeed-Vary` | ✅ Full support |
| `X-LiteSpeed-Purge` | ✅ Full support |
| ESI processing | ✅ Full support |
| Mobile vary | ✅ Via `mobile_rules` |
| Role-based cache | ✅ Via `cache_exc_roles` |
| UCSS/ESI purge | ✅ Via `PurgeTarget::UCSS`/`ESI` |