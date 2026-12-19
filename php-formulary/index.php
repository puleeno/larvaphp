<?php
/**
 * LarvaPHP - Basic Index Front Controller
 * Optimized for PHP 8.3+ with LiteSpeed Cache compatibility
 * 
 * @package LarvaPHP
 * @version 1.0
 */

declare(strict_types=1);

// Ensure PHP 8.3+
if (PHP_VERSION_ID < 80300) {
    http_response_code(500);
    header('Content-Type: text/plain');
    exit('LarvaPHP requires PHP 8.3 or higher. Current: ' . PHP_VERSION);
}

// Set content type
header('Content-Type: text/html; charset=utf-8');

// Detect LiteSpeed Cache headers from request
$isLiteSpeedServer = strpos($_SERVER['SERVER_SOFTWARE'] ?? '', 'LiteSpeed') !== false
    || isset($_SERVER['LITESPEED_SERVER_TYPE']);

// Basic cache control response
$cacheControl = 'public,max-age=3600';
if (isset($_SERVER['HTTP_X_LITE_SPEED_PURGE'])) {
    header('X-LiteSpeed-Purge-Status: received');
}

// Simple response
echo <<<HTML
<!DOCTYPE html>
<html lang="vi">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>LarvaPHP - LiteSpeed Cache Ready</title>
    <style>
        body { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif; margin: 0; padding: 2rem; background: #f5f5f7; }
        .container { max-width: 800px; margin: 0 auto; background: white; padding: 2rem; border-radius: 12px; box-shadow: 0 4px 6px rgba(0,0,0,0.1); }
        h1 { color: #1a1a2e; margin-bottom: 1rem; }
        .badge { display: inline-block; padding: 0.25rem 0.75rem; border-radius: 20px; font-size: 0.875rem; font-weight: 600; }
        .badge-success { background: #d4edda; color: #155724; }
        .badge-info { background: #cce5ff; color: #004085; }
        .code-block { background: #f8f9fa; padding: 1rem; border-radius: 6px; border-left: 4px solid #007bff; font-family: monospace; font-size: 0.875rem; overflow-x: auto; }
        .feature-list { list-style: none; padding: 0; }
        .feature-list li { padding: 0.5rem 0; border-bottom: 1px solid #eee; }
        .feature-list li:last-child { border-bottom: none; }
    </style>
</head>
<body>
    <div class="container">
        <h1>🚀 LarvaPHP + LiteSpeed Cache</h1>
        <p>PHP Version: <code><?= htmlspecialchars(PHP_VERSION) ?></code></p>
        <p>Server: <code><?= htmlspecialchars($_SERVER['SERVER_SOFTWARE'] ?? 'LarvaPHP') ?></code></p>
        
        <span class="badge badge-success">PHP 8.3+</span>
        <span class="badge badge-info"><?= $isLiteSpeedServer ? 'LiteSpeed Detected' : 'Standalone Mode' ?></span>
        
        <h2>Tính năng hỗ trợ</h2>
        <ul class="feature-list">
            <li>✅ X-LiteSpeed-Cache-Control header</li>
            <li>✅ X-LiteSpeed-Tag header</li>
            <li>✅ X-LiteSpeed-Vary header</li>
            <li>✅ X-LiteSpeed-Purge processing</li>
            <li>✅ ESI (Edge Side Includes)</li>
            <li>✅ WordPress-compatible routing</li>
        </ul>

        <h2>Ví dụ sử dụng</h2>
        <div class="code-block">
&lt;?php<br>
// Set cache control<br>
header('X-LiteSpeed-Cache-Control: public,max-age=3600');<br><br>
// Add cache tag<br>
header('X-LiteSpeed-Tag: post_123,category_456');<br><br>
// Add vary<br>
header('X-LiteSpeed-Vary: cookie=wordpress_logged_in_*,Accept-Language');
        </div>

        <h2>Test URLs</h2>
        <ul class="feature-list">
            <li><a href="/litespeed-cache/cache-control.php">Cache Control Demo</a></li>
            <li><a href="/litespeed-cache/esi-block.php">ESI Block Demo</a></li>
            <li><a href="/litespeed-cache/purge.php">Purge Endpoint</a></li>
            <li><a href="/litespeed-cache/vary.php">Vary Header Demo</a></li>
            <li><a href="/litespeed-cache/tags.php">Cache Tags Demo</a></li>
            <li><a href="/api/">API Endpoint Demo</a></li>
        </ul>
    </div>
</body>
</html>
HTML;