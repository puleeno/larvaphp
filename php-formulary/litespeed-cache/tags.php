<?php
/**
 * LarvaPHP - LiteSpeed Cache Tags Demo
 * Demonstrates X-LiteSpeed-Tag header for smart purging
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

// Simulate post data
$postId = (int) ($_GET['post_id'] ?? 123);
$postType = $_GET['post_type'] ?? 'post';
$categoryId = (int) ($_GET['category_id'] ?? 456);
$tagSlug = $_GET['tag_slug'] ?? 'featured';
$httpCode = 200;

// Build cache tags
$tags = [];

// Post tag
$tags[] = 'post_' . $postId;

// Term tag (category)
$tags[] = 'category_' . $categoryId;

// Post type tag
$tags[] = 'posttype_' . $postType;

// Tag slug
$tags[] = 'tag_slug_' . $tagSlug;

// Home page tag (if homepage)
if (($_SERVER['REQUEST_URI'] ?? '') === '/' || empty($_SERVER['REQUEST_URI'] ?? '')) {
    $tags[] = 'home';
    $tags[] = 'frontpage';
}

// Feed tag (if feed)
if (str_contains($_SERVER['REQUEST_URI'] ?? '', '/feed/')) {
    $tags[] = 'feed';
}

// HTTP code tag
$tags[] = 'http_' . $httpCode;

// Private tag (for logged-in content)
if (isset($_COOKIE['wordpress_logged_in_'])) {
    $tags[] = 'private_user_' . session_id();
}

// ESI tag
if (isset($_GET['esi_block'])) {
    $tags[] = 'esi_' . $_GET['esi_block'];
}

$tagHeaderValue = implode(',', $tags);
header('X-LiteSpeed-Tag: ' . $tagHeaderValue);

// Also set cache control
header('X-LiteSpeed-Cache-Control: public,max-age=3600');

echo <<<HTML
<!DOCTYPE html>
<html lang="vi">
<head>
    <meta charset="UTF-8">
    <title>LarvaPHP - Cache Tags Demo</title>
    <style>
        body { font-family: system-ui, -apple-system, sans-serif; padding: 2rem; background: #f8fafc; }
        .card { background: white; padding: 2rem; border-radius: 12px; max-width: 800px; margin: 0 auto; box-shadow: 0 1px 3px rgba(0,0,0,0.1); }
        h1 { color: #0f172a; font-size: 1.5rem; margin-bottom: 1rem; }
        .header-display { background: #f1f5f9; padding: 1rem; border-radius: 8px; font-family: monospace; font-size: 0.875rem; margin: 1rem 0; white-space: pre-wrap; }
        .tag-list { display: flex; flex-wrap: wrap; gap: 0.5rem; margin-top: 1rem; }
        .tag { background: #dbeafe; color: #1e40af; padding: 0.25rem 0.75rem; border-radius: 6px; font-size: 0.875rem; font-family: monospace; }
        table { width: 100%; border-collapse: collapse; margin-top: 1rem; }
        th, td { padding: 0.75rem; text-align: left; border-bottom: 1px solid #e2e8f0; }
        th { background: #f8fafc; font-weight: 600; color: #475569; }
        .purge-example { background: #fef2f2; padding: 1rem; border-radius: 8px; margin-top: 1rem; font-family: monospace; font-size: 0.875rem; }
    </style>
</head>
<body>
    <div class="card">
        <h1>🏷️ X-LiteSpeed-Tag</h1>
        
        <div class="header-display">
            X-LiteSpeed-Tag: <?= htmlspecialchars($tagHeaderValue) ?>
        </div>
        
        <div class="tag-list">
            <?php foreach (explode(',', $tagHeaderValue) as $tag): ?>
            <span class="tag"><?= htmlspecialchars($tag) ?></span>
            <?php endforeach; ?>
        </div>
        
        <table>
            <tr><th>Tag Type</th><th>Value</th><th>Purge Command</th></tr>
            <tr><td>Post</td><td><?= $postId ?></td><td><code>X-LiteSpeed-Purge: tag:post_<?= $postId ?></code></td></tr>
            <tr><td>Category</td><td><?= $categoryId ?></td><td><code>X-LiteSpeed-Purge: tag:category_<?= $categoryId ?></code></td></tr>
            <tr><td>Post Type</td><td><?= htmlspecialchars($postType) ?></td><td><code>X-LiteSpeed-Purge: posttype:<?= htmlspecialchars($postType) ?></code></td></tr>
            <tr><td>Tag Slug</td><td><?= htmlspecialchars($tagSlug) ?></td><td><code>X-LiteSpeed-Purge: tag_slug:<?= htmlspecialchars($tagSlug) ?></code></td></tr>
        </table>

        <div class="purge-example">
            <strong>Ví dụ purge lệnh:</strong><br>
            # Purge toàn bộ cache<br>
            X-LiteSpeed-Purge: all<br><br>
            # Purge theo post<br>
            X-LiteSpeed-Purge: post:<?= $postId ?><br><br>
            # Purge theo tag<br>
            X-LiteSpeed-Purge: tag:post_<?= $postId ?>
        </div>

        <p>
            <a href="?post_id=456&post_type=page&category_id=789&tag_slug=news">Thay đổi tham số</a> |
            <a href="/">← Quay lại</a>
        </p>
    </div>
</body>
</html>
HTML;