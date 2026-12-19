<?php
/**
 * LarvaPHP - ESI (Edge Side Includes) Demo
 * Demonstrates ESI block rendering for LiteSpeed Cache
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

// ESI block configuration
$esiBlocks = [
    [
        'src' => '/esi/recent-posts',
        'ttl' => 300,
        'private' => false,
        'vary' => [],
        'control' => 'public,max-age=300',
    ],
    [
        'src' => '/esi/user-profile',
        'ttl' => 60,
        'private' => true,
        'vary' => ['cookie=wordpress_logged_in_*'],
        'control' => 'private,max-age=60',
    ],
    [
        'src' => '/esi/cart-count',
        'ttl' => 10,
        'private' => true,
        'vary' => ['cookie=woocommerce_items_in_cart'],
        'control' => 'private,max-age=10,silence',
    ],
];

// Detect if request is for an ESI block
$isESIRequest = isset($_SERVER['HTTP_X_LITE_SPEED_ESI']) || isset($_GET['esi_block']);

if ($isESIRequest) {
    // Return ESI fragment content
    $blockId = $_GET['esi_block'] ?? 'default';
    header('X-LiteSpeed-Cache-Control: private,max-age=300,esi=on');
    echo json_encode(['block' => $blockId, 'content' => 'ESI fragment content for: ' . htmlspecialchars($blockId), 'ttl' => 300]);
    exit;
}

// Build ESI include tags
$esiTags = '';
foreach ($esiBlocks as $block) {
    $tag = '<esi:include src="' . htmlspecialchars($block['src'], ENT_QUOTES) . '"';
    $tag .= ' ttl="' . $block['ttl'] . '"';
    if ($block['private']) {
        $tag .= ' private="1"';
    }
    if (!empty($block['vary'])) {
        $tag .= ' vary="' . implode(',', $block['vary']) . '"';
    }
    $tag .= ' control="' . htmlspecialchars($block['control'], ENT_QUOTES) . '"';
    $tag .= '/>';
    $esiTags .= $tag . "\n";
}

echo <<<HTML
<!DOCTYPE html>
<html lang="vi">
<head>
    <meta charset="UTF-8">
    <title>LarvaPHP - ESI Demo</title>
    <style>
        body { font-family: system-ui, -apple-system, sans-serif; padding: 2rem; background: #f8fafc; }
        .card { background: white; padding: 2rem; border-radius: 12px; max-width: 800px; margin: 0 auto; box-shadow: 0 1px 3px rgba(0,0,0,0.1); }
        h1 { color: #0f172a; font-size: 1.5rem; margin-bottom: 1rem; }
        .esi-demo { background: #f1f5f9; padding: 1rem; border-radius: 8px; border: 1px dashed #cbd5e1; margin: 1rem 0; font-family: monospace; font-size: 0.875rem; white-space: pre-wrap; }
        .badge { display: inline-block; padding: 0.25rem 0.6rem; border-radius: 6px; font-size: 0.75rem; font-weight: 600; margin-right: 0.5rem; }
        .badge-private { background: #dbeafe; color: #1e40af; }
        .badge-public { background: #dcfce7; color: #166534; }
        table { width: 100%; border-collapse: collapse; margin-top: 1rem; }
        th, td { padding: 0.75rem; text-align: left; border-bottom: 1px solid #e2e8f0; }
        th { background: #f8fafc; font-weight: 600; color: #475569; }
    </style>
</head>
<body>
    <div class="card">
        <h1>🧩 ESI (Edge Side Includes)</h1>
        
        <p>ESI cho phép cache các đoạn HTML riêng biệt với TTL khác nhau.</p>
        
        <div class="esi-demo">
&lt;!-- Main page with ESI blocks --&gt;
&lt;html&gt;
  &lt;body&gt;
    &lt;header&gt;Site Header&lt;/header&gt;
    
    {$esiTags}
    
    &lt;footer&gt;Site Footer&lt;/footer&gt;
  &lt;/body&gt;
&lt;/html&gt;
        </div>
        
        <table>
            <tr><th>ESI Block</th><th>TTL</th><th>Private</th><th>Vary</th><th>Control</th></tr>
            <?php foreach ($esiBlocks as $block): ?>
            <tr>
                <td><?= htmlspecialchars($block['src']) ?></td>
                <td><?= $block['ttl'] ?>s</td>
                <td><span class="badge <?= $block['private'] ? 'badge-private' : 'badge-public' ?>"><?= $block['private'] ? 'Yes' : 'No' ?></span></td>
                <td><?= $block['vary'] ? implode(', ', $block['vary']) : '-' ?></td>
                <td><?= htmlspecialchars($block['control']) ?></td>
            </tr>
            <?php endforeach; ?>
        </table>

        <p><a href="/esi-block.php?esi_block=recent-posts">Test ESI Fragment</a> | <a href="/">← Quay lại</a></p>
    </div>
</body>
</html>
HTML;