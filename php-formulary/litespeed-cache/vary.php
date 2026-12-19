<?php
/**
 * LarvaPHP - LiteSpeed Cache Vary Header Demo
 * Demonstrates X-LiteSpeed-Vary header for cache differentiation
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

// Configure vary cookies (supports * wildcard)
$varyCookies = [
    'wordpress_logged_in_*',
    'woocommerce_items_in_cart',
    'wp_woocommerce_session_*',
];

// Configure vary headers
$varyHeaders = [
    'Accept-Language',
    'Accept-Encoding',
];

// Custom vary values
$customVary = [
    'currency' => 'USD',
    'region' => 'US',
];

// Build X-LiteSpeed-Vary header value
$varyParts = [];

// Cookie vary
foreach ($varyCookies as $cookie) {
    $cookieName = rtrim($cookie, '*');
    $cookieValue = $_COOKIE[$cookieName] ?? ($_COOKIE[$cookie] ?? '');
    $varyParts[] = $cookieName . '=' . $cookieValue;
}

// Header vary
foreach ($varyHeaders as $header) {
    $headerLower = strtolower($header);
    $value = $_SERVER['HTTP_' . str_replace('-', '_', strtoupper($header))] ?? '';
    $varyParts[] = $header . '=' . $value;
}

// Custom vary values
foreach ($customVary as $key => $val) {
    $varyParts[] = $key . '=' . $val;
}

$varyHeaderValue = implode(',', $varyParts);
header('X-LiteSpeed-Vary: ' . $varyHeaderValue);

// Standard Vary header
$httpVaryParts = [];
if (!empty($varyCookies)) $httpVaryParts[] = 'Cookie';
$httpVaryParts = array_merge($httpVaryParts, $varyHeaders);
header('Vary: ' . implode(', ', $httpVaryParts));

echo <<<HTML
<!DOCTYPE html>
<html lang="vi">
<head>
    <meta charset="UTF-8">
    <title>LarvaPHP - Vary Header Demo</title>
    <style>
        body { font-family: system-ui, -apple-system, sans-serif; padding: 2rem; background: #f8fafc; }
        .card { background: white; padding: 2rem; border-radius: 12px; max-width: 800px; margin: 0 auto; box-shadow: 0 1px 3px rgba(0,0,0,0.1); }
        h1 { color: #0f172a; font-size: 1.5rem; margin-bottom: 1rem; }
        .header-display { background: #f1f5f9; padding: 1rem; border-radius: 8px; font-family: monospace; font-size: 0.875rem; margin: 1rem 0; }
        table { width: 100%; border-collapse: collapse; margin-top: 1rem; }
        th, td { padding: 0.75rem; text-align: left; border-bottom: 1px solid #e2e8f0; }
        th { background: #f8fafc; font-weight: 600; color: #475569; }
        .cookie-demo { background: #fef3c7; padding: 1rem; border-radius: 8px; margin: 1rem 0; }
    </style>
</head>
<body>
    <div class="card">
        <h1>🔄 X-LiteSpeed-Vary</h1>
        
        <div class="header-display">
            X-LiteSpeed-Vary: <?= htmlspecialchars($varyHeaderValue) ?>
        </div>
        
        <div class="cookie-demo">
            <strong>Cookie hiện tại:</strong><br>
            <?php foreach ($_COOKIE as $name => $value): ?>
            <code><?= htmlspecialchars($name) ?></code> = <?= htmlspecialchars(substr($value, 0, 20)) . (strlen($value) > 20 ? '...' : '') ?><br>
            <?php endforeach; ?>
            <?php if (empty($_COOKIE)): <em>Không có cookie</em><?php endif; ?>
        </div>
        
        <table>
            <tr><th>Vary Source</th><th>Pattern/Value</th><th>Matched</th></tr>
            <?php foreach ($varyCookies as $cookie): ?>
            <tr>
                <td><?= htmlspecialchars($cookie) ?></td>
                <td><?= htmlspecialchars($_COOKIE[rtrim($cookie, '*')] ?? '(không có)') ?></td>
                <td><?= isset($_COOKIE[rtrim($cookie, '*')]) || isset($_COOKIE[$cookie]) ? '✅' : '❌' ?></td>
            </tr>
            <?php endforeach; ?>
            <?php foreach ($varyHeaders as $header): ?>
            <tr>
                <td><?= htmlspecialchars($header) ?></td>
                <td><?= htmlspecialchars($_SERVER['HTTP_' . str_replace('-', '_', strtoupper($header))] ?? '(không có)') ?></td>
                <td>✅</td>
            </tr>
            <?php endforeach; ?>
            <?php foreach ($customVary as $key => $val): ?>
            <tr>
                <td><?= htmlspecialchars($key) ?></td>
                <td><?= htmlspecialchars($val) ?></td>
                <td>✅</td>
            </tr>
            <?php endforeach; ?>
        </table>

        <p><a href="/">← Quay lại trang chủ</a></p>
    </div>
</body>
</html>
HTML;