<?php
/**
 * LarvaPHP - LiteSpeed Cache Purge Endpoint
 * Handles X-LiteSpeed-Purge header processing
 * 
 * @package LarvaPHP
 * @version 1.0
 */

declare(strict_types=1);

if (PHP_VERSION_ID < 80300) {
    http_response_code(500);
    exit('PHP 8.3+ required');
}

header('Content-Type: application/json; charset=utf-8');

// Parse X-LiteSpeed-Purge header
$purgeHeader = $_SERVER['HTTP_X_LITE_SPEED_PURGE'] ?? $_GET['purge'] ?? '';

$targets = [];
if ($purgeHeader) {
    foreach (explode(',', $purgeHeader) as $raw) {
        $raw = trim($raw);
        if (empty($raw)) continue;
        
        $lower = strtolower($raw);
        if ($lower === 'all') {
            $targets[] = ['type' => 'all', 'value' => null];
        } elseif (str_starts_with($lower, 'url:')) {
            $targets[] = ['type' => 'url', 'value' => substr($raw, 4)];
        } elseif (str_starts_with($lower, 'tag:')) {
            $targets[] = ['type' => 'tag', 'value' => substr($raw, 4)];
        } elseif (str_starts_with($lower, 'post:')) {
            $targets[] = ['type' => 'post', 'value' => (int) substr($raw, 5)];
        } elseif (str_starts_with($lower, 'posttype:')) {
            $targets[] = ['type' => 'posttype', 'value' => substr($raw, 9)];
        } elseif (str_starts_with($lower, 'category:')) {
            $targets[] = ['type' => 'category', 'value' => substr($raw, 9)];
        } elseif (str_starts_with($lower, 'tag_slug:')) {
            $targets[] = ['type' => 'tag_slug', 'value' => substr($raw, 9)];
        } elseif (str_starts_with($lower, 'esi:')) {
            $targets[] = ['type' => 'esi', 'value' => substr($raw, 4)];
        } elseif (str_starts_with($lower, 'private:')) {
            $targets[] = ['type' => 'private', 'value' => substr($raw, 8)];
        } elseif ($lower === 'private_all') {
            $targets[] = ['type' => 'private_all', 'value' => null];
        } elseif ($lower === 'object' || $lower === 'objectcache') {
            $targets[] = ['type' => 'object', 'value' => null];
        } elseif ($lower === 'ucss') {
            $targets[] = ['type' => 'ucss', 'value' => null];
        } else {
            $targets[] = ['type' => 'url', 'value' => $raw];
        }
    }
}

// Process purge targets
$results = [];
foreach ($targets as $target) {
    $results[] = [
        'target' => $target,
        'status' => 'queued',
        'timestamp' => gmdate('Y-m-d\TH:i:s\Z'),
    ];
}

echo json_encode([
    'success' => true,
    'message' => count($targets) . ' purge target(s) processed',
    'targets' => $results,
], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES);