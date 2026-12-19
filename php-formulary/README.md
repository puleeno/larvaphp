# LarvaPHP PHP Formulary

Bộ sưu tập các file PHP mẫu (formulary) tối ưu cho **LarvaPHP** web server, chỉ hỗ trợ **PHP 8.3 trở lên**.

## Cấu trúc

```
php-formulary/
├── README.md
├── php.ini                          # Cấu hình PHP 8.3+ tối ưu
├── index.php                        # Trang chủ demo
├── litespeed-cache/                 # Tính năng LiteSpeed Cache
│   ├── cache-control.php            # X-LiteSpeed-Cache-Control
│   ├── esi-block.php                # ESI (Edge Side Includes)
│   ├── purge.php                    # Xử lý purge requests
│   ├── vary.php                     # X-LiteSpeed-Vary header
│   └── tags.php                     # X-LiteSpeed-Tag header
├── wordpress/                       # WordPress-compatible front controller
│   └── index.php
└── api/                             # REST API endpoints
    └── index.php
```

## Yêu cầu hệ thống

- **PHP 8.3+** (không hỗ trợ PHP 8.2 vàBelow)
- **LarvaPHP 1.15.0+**
- **macOS** (dành cho bottle build)

## Cài đặt PHP 8.3 trên macOS

### Sử dụng Homebrew

```bash
# Cài đặt PHP 8.3
brew install php@8.3

# Link vào PATH
brew link --force --overwrite php@8.3

# Kiểm tra phiên bản
php -v
# PHP 8.3.x (cli)
```

### Cài đặt các extension cần thiết

```bash
brew install php@8.3-mysqli php@8.3-pdo-mysql php@8.3-opcache php@8.3-curl
```

## Chạy LarvaPHP với PHP formulary

### Sử dụng CGI executor (mặc định)

```bash
# Build LarvaPHP
cargo build --release --bin larva-php

# Chạy với document root là php-formulary
./target/release/larva-php --root ./php-formulary --addr 127.0.0.1:8080

# Truy cập
open http://127.0.0.1:8080
```

### Sử dụng embedded PHP (FFI)

```bash
cargo build --release --features embedded --bin larva-php

LARVA_PHP_EXECUTOR=ffi ./target/release/larva-php --root ./php-formulary --addr 127.0.0.1:8080 --embedded
```

## Build Bottle cho macOS

Bottle là bản build prebuilt để phân phối nhanh trên macOS.

```bash
# Chạy script build bottle
chmod +x build-macos-bottle.sh
./build-macos-bottle.sh
```

Script sẽ:
1. Build LarvaPHP release với embedded PHP
2. Tạo cấu trúc bottle
3. Package thành tarball `.tar.gz`

## Ví dụ sử dụng LiteSpeed Cache

### Cache Control Header

```php
header('X-LiteSpeed-Cache-Control: public,max-age=3600');
header('Cache-Control: public, max-age=3600');
```

### Cache Tag (để purge thông minh)

```php
header('X-LiteSpeed-Tag: post_123,category_456,posttype_post');
```

### Vary Header (phân biệt cache theo cookie/header)

```php
header('X-LiteSpeed-Vary: cookie=wordpress_logged_in_*,Accept-Language');
```

### ESI Block

```html
<esi:include src="/widget/recent-posts" ttl="300" private="1" control="private,max-age=300"/>
```

### Purge Request

```bash
# Purge toàn bộ cache
curl -X PURGE http://127.0.0.1:8080/ -H "X-LiteSpeed-Purge: all"

# Purge theo URL
curl -X PURGE http://127.0.0.1:8080/post/1 -H "X-LiteSpeed-Purge: url:/post/1"

# Purge theo tag
curl -X PURGE http://127.0.0.1:8080/ -H "X-LiteSpeed-Purge: tag:post_123"
```

## PHP 8.3+ Tính năng được sử dụng

- `readonly` classes
- `enum` (tương thích)
- `match` expression
- `nullsafe` operator `?->`
- `str_contains()`, `str_starts_with()`, `str_ends_with()`
- `fn()` arrow functions
- `Named arguments`
- `Constructor property promotion`

## License

MIT