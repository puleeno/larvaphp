<?php
/**
 * LarvaPHP - LiteSpeed Cache Control Demo
 * Demonstrates X-LiteSpeed-Cache-Control header management
 * 
 * @package LarvaPHP
 * @version 1.0
 */

declare(strict_types=1);

if (PHP_VERSION_ID < 80300) {
    http_response_code(500);
    exit('PHP 8.3+ required');
}

header('Content-Type: text/html; charset=utf-8');

// Get request context
$method = $_SERVER['REQUEST_METHOD'] ?? 'GET';
$path = parse_url($_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH);
$isGetOrHead = in_array($method, ['GET', 'HEAD'], true);
$hasAuthCookie = isset($_COOKIE['wordpress_logged_in_']) || isset($_COOKIE['authorization']);
$hasSessionCookie = isset($_COOKIE['PHPSESSID']);

// Determine cacheability
$cacheable = true;
$ttl = 3600;
$control = 'public';
$reason = '';

if (!$isGetOrHead) {
    $cacheable = false;
    $control = 'no-cache';
    $reason = 'Non-GET/HEAD method';
} elseif (str_starts_with($path, '/wp-admin') || str_starts_with($path, '/wp-login.php')) {
    $cacheable = false;
    $control = 'no-cache';
    $reason = 'Admin path excluded';
} elseif ($hasAuthCookie) {
    $control = 'private';
    $ttl = 1800;
    $reason = 'Authenticated user - private cache';
} elseif ($hasSessionCookie) {
    $control = 'private';
    $ttl = 1800;
    $reason = 'Session cookie present - private cache';
}

// Build X-LiteSpeed-Cache-Control header
$parts = [$control];
if (!$cacheable) {
    $parts[0] = 'no-cache';
} else {
    $parts[] = 'max-age=' . $ttl;
}
if ($reason) {
    // Reason is for logging, not header
}
header('X-LiteSpeed-Cache-Control: ' . implode(',', $parts));

// Standard Cache-Control for compatibility
if ($cacheable) {
    header('Cache-Control: ' . $control . ', max-age=' . $ttl);
} else {
    header('Cache-Control: no-cache, no-store, must-revalidate');
}

echo <<<HTML
<!DOCTYPE html>
<html lang="vi">
<head>
    <meta charset="UTF-8">
    <title>LarvaPHP - Cache Control Demo</title>
    <style>
        body { font-family: system-ui, -apple-system, sans-serif; padding: 2rem; background: #f8fafc; }
        .card { background: white; padding: 2rem; border-radius: 12px; max-width: 800px; margin: 0 auto; box-shadow: 0 1px 3px rgba(0,0,0,0.1); }
        h1 { color: #0f172a; font-size: 1.5rem; margin-bottom: 1rem; }
        .header-display { background: #f1f5f9; padding: 1rem; border-radius: 8px; font-family: monospace; font-size: 0.875rem; margin: 1rem 0; }
        .badge { display: inline-block; padding: 0.25rem 0.6rem; border-radius: 6px; font-size: 0.75rem; font-weight: 600; margin-right: 0.5rem; }
        .badge-public { background: #dcfce7; color: #166534; }
        .badge-private { background: #dbeafe; color: #1e40af; }
        .badge-no-cache { background: #fef2f2; color: #991b1b; }
        table { width: 100%; border-collapse: collapse; margin-top: 1rem; }
        th, td { padding: 0.75rem; text-align: left; border-bottom: 1px solid #e2e8f0; }
        th { background: #f8fafc; font-weight: 600; color: #475569; }
    </style>
</head>
<body>
    <div class="card">
        <h1>📦 X-LiteSpeed-Cache-Control</h1>
        
        <div class="header-display">
            X-LiteSpeed-Cache-Control: <?= htmlspecialchars($control . ($cacheable ? ',max-age=' . $ttl : '')) ?>
        </div>
        
        <table>
            <tr><th>Thuộc tính</th><th>Giá trị</th></tr>
            <tr><td>Cacheable</td><td><span class="badge <?= $cacheable ? 'badge-public' : 'badge-no-cache' ?>"><?= $cacheable ? 'YES' : 'NO' ?></span></td></tr>
            <tr><td>Control</td><td><?= htmlspecialchars($control) ?></td></tr>
            <tr><td>TTL</td><td><?= $ttl ?> giây</td></tr>
            <tr><td>Method</td><td><?= htmlspecialchars($method) ?></td></tr>
            <tr><td>Path</td><td><?= htmlspecialchars($path) ?></td></tr>
            <tr><td>Reason</td><td><?= htmlspecialchars($reason ?: 'Default cacheable') ?></td></tr>
        </table>

        <p><a href="/">← Quay lại trang chủ</a></p>
    </div>
</body>
</html>
HTML;