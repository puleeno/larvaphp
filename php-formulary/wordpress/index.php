<?php
/**
 * LarvaPHP - WordPress-Compatible Front Controller
 * Optimized for PHP 8.3+ with LiteSpeed Cache integration
 * 
 * Place this file at your document root as index.php
 * 
 * @package LarvaPHP
 * @version 1.0
 */

declare(strict_types=1);

if (PHP_VERSION_ID < 80300) {
    http_response_code(500);
    header('Content-Type: text/plain');
    exit('LarvaPHP requires PHP 8.3 or higher. Current: ' . PHP_VERSION);
}

// =========================================================================
// LiteSpeed Cache Integration Helpers
// =========================================================================

/**
 * Set X-LiteSpeed-Cache-Control header
 */
function lsc_set_cache_control(string $control, int $ttl = 0, bool $noCache = false): void {
    if ($noCache) {
        header('X-LiteSpeed-Cache-Control: no-cache');
        header('Cache-Control: no-cache, no-store, must-revalidate');
        return;
    }
    $parts = [$control];
    if ($ttl > 0) {
        $parts[] = 'max-age=' . $ttl;
    }
    header('X-LiteSpeed-Cache-Control: ' . implode(',', $parts));
    header('Cache-Control: ' . $control . ', max-age=' . $ttl);
}

/**
 * Add X-LiteSpeed-Tag header
 */
function lsc_add_tag(string $tag): void {
    $existing = $_SERVER['HTTP_X_LITE_SPEED_TAG'] ?? '';
    $tags = array_filter(array_merge(explode(',', $existing), [$tag]));
    header('X-LiteSpeed-Tag: ' . implode(',', array_unique($tags)));
}

/**
 * Set X-LiteSpeed-Vary header
 */
function lsc_set_vary(array $vary): void {
    header('X-LiteSpeed-Vary: ' . implode(',', $vary));
}

/**
 * Check if request should be cached
 */
function lsc_is_cacheable(): bool {
    $method = $_SERVER['REQUEST_METHOD'] ?? 'GET';
    $path = parse_url($_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH);
    
    // Only GET/HEAD
    if (!in_array($method, ['GET', 'HEAD'], true)) {
        return false;
    }
    
    // Exclude admin/login/cron
    $excludedPaths = ['/wp-admin', '/wp-login.php', '/wp-cron.php', '/wp-json', '/xmlrpc.php'];
    foreach ($excludedPaths as $prefix) {
        if (str_starts_with($path, $prefix)) {
            return false;
        }
    }
    
    // Exclude auth cookies
    if (isset($_COOKIE['wordpress_logged_in_']) || isset($_COOKIE['authorization'])) {
        return false;
    }
    
    return true;
}

/**
 * Detect if user is logged in (WordPress)
 */
function lsc_is_logged_in(): bool {
    return isset($_COOKIE['wordpress_logged_in_']);
}

// =========================================================================
// Request Processing
// =========================================================================

$requestUri = $_SERVER['REQUEST_URI'] ?? '/';
$path = parse_url($requestUri, PHP_URL_PATH) ?? '/';
$query = parse_url($requestUri, PHP_URL_QUERY) ?? '';
$method = $_SERVER['REQUEST_METHOD'] ?? 'GET';

// Handle REST API
if (str_starts_with($path, '/wp-json')) {
    lsc_set_cache_control('public', 3600);
    if (lsc_is_logged_in()) {
        lsc_set_cache_control('no-cache', 0, true);
    }
    echo json_encode(['route' => 'rest', 'path' => $path]);
    exit;
}

// Handle purge requests
if (isset($_SERVER['HTTP_X_LITE_SPEED_PURGE'])) {
    header('Content-Type: application/json');
    echo json_encode(['status' => 'purge_received', 'header' => $_SERVER['HTTP_X_LITE_SPEED_PURGE']]);
    exit;
}

// Handle ESI blocks
if (isset($_GET['esi_block'])) {
    header('Content-Type: application/json');
    header('X-LiteSpeed-Cache-Control: private,max-age=300,esi=on');
    echo json_encode([
        'block' => $_GET['esi_block'],
        'content' => '<!-- ESI fragment: ' . htmlspecialchars($_GET['esi_block']) -->',
    ]);
    exit;
}

// =========================================================================
// Cache Control Logic
// =========================================================================

$isCacheable = lsc_is_cacheable();
$isLoggedIn = lsc_is_logged_in();

if ($isCacheable) {
    // Public cache for anonymous users
    lsc_set_cache_control('public', 3600);
    lsc_add_tag('home');
    
    // Detect content type from path
    if (str_ends_with($path, '/feed/') || str_contains($query, 'feed=')) {
        lsc_add_tag('feed');
        lsc_set_cache_control('public', 3600);
    }
} elseif ($isLoggedIn) {
    // Private cache for logged-in users
    lsc_set_cache_control('private', 1800);
    lsc_add_tag('private_user_' . session_id());
    lsc_set_vary(['cookie=wordpress_logged_in_*']);
} else {
    // No cache for admin, POST, etc.
    lsc_set_cache_control('no-cache', 0, true);
}

// =========================================================================
// Route Handling (WordPress-style permalinks)
// =========================================================================

$routes = [
    '/' => 'home',
    '/about' => 'page',
    '/contact' => 'page',
    '/blog' => 'archive',
];

$route = $routes[$path] ?? 'post';

// Extract post slug for permalinks
$postSlug = trim($path, '/');
if ($postSlug && !isset($routes[$path])) {
    $route = 'post';
    lsc_add_tag('post_' . md5($postSlug));
    lsc_add_tag('posttype_' . $route);
}

// =========================================================================
// Output
// =========================================================================

header('Content-Type: text/html; charset=utf-8');
header('X-LiteSpeed-Cache: HIT');

echo <<<HTML
<!DOCTYPE html>
<html lang="vi">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>LarvaPHP - WordPress Compatible</title>
    <style>
        body { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif; margin: 0; padding: 2rem; background: #f8fafc; }
        .container { max-width: 800px; margin: 0 auto; background: white; padding: 2rem; border-radius: 12px; box-shadow: 0 1px 3px rgba(0,0,0,0.1); }
        h1 { color: #0f172a; font-size: 1.5rem; margin-bottom: 0.5rem; }
        .meta { color: #64748b; font-size: 0.875rem; margin-bottom: 1.5rem; }
        .badge { display: inline-block; padding: 0.25rem 0.6rem; border-radius: 6px; font-size: 0.75rem; font-weight: 600; margin-right: 0.5rem; }
        .badge-hit { background: #dcfce7; color: #166534; }
        .badge-miss { background: #fef2f2; color: #991b1b; }
        .code-block { background: #f1f5f9; padding: 1rem; border-radius: 8px; font-family: monospace; font-size: 0.875rem; overflow-x: auto; }
        .nav { margin-top: 2rem; padding-top: 1rem; border-top: 1px solid #e2e8f0; }
        .nav a { color: #2563eb; text-decoration: none; margin-right: 1rem; }
        .nav a:hover { text-decoration: underline; }
    </style>
</head>
<body>
    <div class="container">
        <h1><?= htmlspecialchars(ucfirst($route)) ?> - LarvaPHP</h1>
        
        <div class="meta">
            <span class="badge badge-hit">Cache: HIT</span>
            <span class="badge"><?= $isCacheable ? 'Public' : 'Private' ?> Cache</span>
            <span class="badge"><?= $isLoggedIn ? 'Logged In' : 'Anonymous' ?></span>
            <span class="badge">PHP <?= phpversion() ?></span>
        </div>
        
        <p>Đây là trang <strong><?= htmlspecialchars($route) ?></strong> được phục vụ bởi LarvaPHP với hỗ trợ LiteSpeed Cache.</p>
        
        <div class="code-block">
&lt;?php<br>
// Route: <?= htmlspecialchars($route) ?><br>
Path: <?= htmlspecialchars($path) ?><br>
Cacheable: <?= $isCacheable ? 'true' : 'false' ?><br>
Logged In: <?= $isLoggedIn ? 'true' : 'false' ?>
        </div>
        
        <div class="nav">
            <a href="/">Trang chủ</a>
            <a href="/about">Giới thiệu</a>
            <a href="/contact">Liên hệ</a>
            <a href="/blog">Blog</a>
            <a href="/hello-world">Bài viết mẫu</a>
        </div>
    </div>
</body>
</html>
HTML;