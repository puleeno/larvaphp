<?php
/**
 * LarvaPHP - API Endpoint Demo
 * REST API with LiteSpeed Cache tags and control
 * 
 * @package LarvaPHP
 * @version 1.0
 */

declare(strict_types=1);

if (PHP_VERSION_ID < 80300) {
    http_response_code(500);
    header('Content-Type: application/json');
    echo json_encode(['error' => 'PHP 8.3+ required']);
    exit;
}

header('Content-Type: application/json; charset=utf-8');

// Get request info
$method = $_SERVER['REQUEST_METHOD'] ?? 'GET';
$path = parse_url($_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH) ?? '/';

// API routes
$routes = [
    'GET' => [
        '/api/' => 'index',
        '/api/posts' => 'list_posts',
        '/api/posts/' => 'list_posts',
        '/api/cache-info' => 'cache_info',
    ],
    'POST' => [
        '/api/posts' => 'create_post',
    ],
    'PUT' => [
        '/api/posts/' => 'update_post',
    ],
    'DELETE' => [
        '/api/posts/' => 'delete_post',
    ],
];

// Normalize path for matching
$matchPath = rtrim($path, '/');
$handler = $routes[$method][$matchPath] ?? null;

// Cache headers based on method
if ($method === 'GET') {
    header('X-LiteSpeed-Cache-Control: public,max-age=3600');
    header('X-LiteSpeed-Tag: api_rest');
    header('Cache-Control: public, max-age=3600');
} else {
    header('X-LiteSpeed-Cache-Control: no-cache');
    header('Cache-Control: no-cache, no-store, must-revalidate');
    // Purge API cache on write
    header('X-LiteSpeed-Purge: tag:api_rest');
}

// Route handlers
$response = [];

if (!$handler) {
    http_response_code(404);
    $response = ['error' => 'Not found', 'path' => $path, 'method' => $method];
} else {
    switch ($handler) {
        case 'index':
            $response = [
                'name' => 'LarvaPHP API',
                'version' => '1.0',
                'php' => PHP_VERSION,
                'endpoints' => [
                    'GET /api/' => 'API info',
                    'GET /api/posts' => 'List posts',
                    'GET /api/cache-info' => 'Cache status',
                ],
            ];
            break;
            
        case 'list_posts':
            $response = [
                'data' => [
                    ['id' => 1, 'title' => 'Hello LarvaPHP', 'slug' => 'hello-larvaphp', 'status' => 'publish'],
                    ['id' => 2, 'title' => 'LiteSpeed Cache Integration', 'slug' => 'litespeed-cache-integration', 'status' => 'publish'],
                ],
                'meta' => ['total' => 2, 'page' => 1, 'per_page' => 20],
            ];
            lsc_add_tag_inline('posttype_post');
            lsc_add_tag_inline('api_posts');
            break;
            
        case 'cache_info':
            $response = [
                'cache_enabled' => true,
                'cache_control' => $_SERVER['HTTP_X_LITE_SPEED_CACHE_CONTROL'] ?? 'not set',
                'cache_tags' => $_SERVER['HTTP_X_LITE_SPEED_TAG'] ?? 'not set',
                'vary' => $_SERVER['HTTP_X_LITE_SPEED_VARY'] ?? 'not set',
                'php_version' => PHP_VERSION,
                'server' => $_SERVER['SERVER_SOFTWARE'] ?? 'LarvaPHP',
            ];
            break;
            
        case 'create_post':
            $input = json_decode(file_get_contents('php://input'), true);
            http_response_code(201);
            $response = ['status' => 'created', 'data' => $input ?? []];
            header('X-LiteSpeed-Purge: tag:api_posts,tag:posttype_post');
            break;
            
        case 'update_post':
            http_response_code(200);
            $response = ['status' => 'updated'];
            header('X-LiteSpeed-Purge: tag:api_posts');
            break;
            
        case 'delete_post':
            http_response_code(200);
            $response = ['status' => 'deleted'];
            header('X-LiteSpeed-Purge: tag:api_posts');
            break;
    }
}

// Helper to add tag (inline since we're in API)
function lsc_add_tag_inline(string $tag): void {
    header('X-LiteSpeed-Tag: ' . $tag, true);
}

echo json_encode($response, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES);