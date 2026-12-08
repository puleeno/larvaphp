//! File Manager Module - cPanel-like file management

use axum::{
    routing::{get, post, put, delete},
    Router,
    extract::{State, Query, Path, Multipart},
    response::{Json, IntoResponse, Response},
    http::{StatusCode, HeaderMap, header},
    body::Body,
};
use serde::{Deserialize, Serialize};
use std::path::{PathBuf, Path as StdPath};
use std::fs;
use std::collections::BTreeMap;
use crate::{PanelState};
use crate::api::{ApiResponse, api_json, api_err};

#[derive(Deserialize)]
pub struct FileQuery {
    pub dir: Option<String>,
    pub path: Option<String>,
}

#[derive(Deserialize)]
pub struct FileOperation {
    pub path: String,
    pub dest: Option<String>,
    pub name: Option<String>,
}

#[derive(Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub type_: String,
    pub size: String,
    pub modified: String,
    pub permissions: String,
    pub is_editable: bool,
}

fn normalize_path(path: &str) -> PathBuf {
    let mut p = path.trim_start_matches('/').replace('/', "\\");
    if p.is_empty() { p = ".".into(); }
    PathBuf::from(p)
}

fn get_file_type(path: &StdPath) -> String {
    if path.is_dir() { "dir".into() } else { "file".into() }
}

fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    if bytes >= GB { format!("{:.1} GB", bytes as f64 / GB as f64) }
    else if bytes >= MB { format!("{:.1} MB", bytes as f64 / MB as f64) }
    else if bytes >= KB { format!("{:.1} KB", bytes as f64 / KB as f64) }
    else { format!("{} B", bytes) }
}

fn format_modified(modified: fs::Metadata) -> String {
    use std::time::SystemTime;
    if let Ok(duration) = modified.modified() {
        let system_time = SystemTime::try_from(duration).ok();
        if let Some(st) = system_time {
            let datetime: chrono::DateTime<chrono::Local> = st.into();
            return datetime.format("%Y-%m-%d %H:%M").to_string();
        }
    }
    "Unknown".into()
}

fn get_permissions(_path: &StdPath) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = _path.metadata() {
            let mode = meta.mode();
            let mut perms = String::new();
            perms.push(if mode & 0o400 != 0 { 'r' } else { '-' });
            perms.push(if mode & 0o200 != 0 { 'w' } else { '-' });
            perms.push(if mode & 0o100 != 0 { 'x' } else { '-' });
            perms.push(if mode & 0o040 != 0 { 'r' } else { '-' });
            perms.push(if mode & 0o020 != 0 { 'w' } else { '-' });
            perms.push(if mode & 0o010 != 0 { 'x' } else { '-' });
            perms.push(if mode & 0o004 != 0 { 'r' } else { '-' });
            perms.push(if mode & 0o002 != 0 { 'w' } else { '-' });
            perms.push(if mode & 0o001 != 0 { 'x' } else { '-' });
            return perms;
        }
    }
    "rw-r--r--".into()
}

fn is_editable(path: &StdPath) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        matches!(ext.to_lowercase().as_str(),
            "txt" | "php" | "html" | "htm" | "css" | "js" | "json" | "xml" | "yaml" | "yml" |
            "ini" | "conf" | "config" | "log" | "md" | "markdown" | "sql" | "sh" | "bat" |
            "py" | "rb" | "pl" | "lua" | "vue" | "jsx" | "tsx" | "ts" | "rs" | "go" | "java" |
            "c" | "cpp" | "h" | "hpp" | "cs" | "vb" | "swift" | "kt" | "scala" | "r" | "m"
        )
    } else {
        false
    }
}

async fn list_files_handler(Query(query): Query<FileQuery>) -> impl IntoResponse {
    let dir = normalize_path(query.dir.as_deref().unwrap_or("."));
    
    if !dir.exists() {
        return api_err("Directory not found");
    }
    
    let mut entries = Vec::new();
    
    match fs::read_dir(&dir) {
        Ok(read_dir) => {
            for entry in read_dir.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                
                if let Ok(meta) = entry.metadata() {
                    let file_type = get_file_type(&path);
                    let size = if file_type == "file" { format_size(meta.len()) } else { "-".into() };
                    let modified = format_modified(meta);
                    let permissions = get_permissions(&path);
                    let editable = file_type == "file" && is_editable(&path);
                    
                    entries.push(FileEntry {
                        name,
                        path: path.to_string_lossy().to_string(),
                        type_: file_type,
                        size,
                        modified,
                        permissions,
                        is_editable: editable,
                    });
                }
            }
        }
        Err(e) => return api_err(&format!("Failed to read directory: {}", e)),
    }
    
    entries.sort_by(|a, b| {
        match (a.type_.as_str(), b.type_.as_str()) {
            ("dir", "file") => std::cmp::Ordering::Less,
            ("file", "dir") => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
    });
    
    api_json(entries)
}

async fn read_file_handler(Query(query): Query<FileQuery>) -> impl IntoResponse {
    let path = normalize_path(query.path.as_deref().unwrap_or(""));
    
    if !path.exists() {
        return api_err("File not found");
    }
    
    if path.is_dir() {
        return api_err("Path is a directory");
    }
    
    match fs::read_to_string(&path) {
        Ok(content) => api_json(content),
        Err(e) => api_err(&format!("Failed to read file: {}", e)),
    }
}

async fn write_file_handler(Json(payload): Json<serde_json::Value>) -> impl IntoResponse {
    let path = normalize_path(payload.get("path").and_then(|v| v.as_str()).unwrap_or(""));
    let content = payload.get("content").and_then(|v| v.as_str()).unwrap_or("");
    
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            return api_err(&format!("Failed to create parent directories: {}", e));
        }
    }
    
    match fs::write(&path, content) {
        Ok(_) => api_json("saved"),
        Err(e) => api_err(&format!("Failed to write file: {}", e)),
    }
}

async fn create_file_handler(Json(payload): Json<FileOperation>) -> impl IntoResponse {
    let path = normalize_path(&payload.path);
    let name = payload.name.unwrap_or_default();
    
    let full_path = if path.is_dir() { path.join(name) } else { path };
    
    if full_path.exists() {
        return api_err("File already exists");
    }
    
    if let Some(parent) = full_path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            return api_err(&format!("Failed to create parent directories: {}", e));
        }
    }
    
    match fs::write(&full_path, "") {
        Ok(_) => api_json("created"),
        Err(e) => api_err(&format!("Failed to create file: {}", e)),
    }
}

async fn create_dir_handler(Json(payload): Json<FileOperation>) -> impl IntoResponse {
    let path = normalize_path(&payload.path);
    let name = payload.name.unwrap_or_default();
    
    let full_path = path.join(name);
    
    if full_path.exists() {
        return api_err("Directory already exists");
    }
    
    match fs::create_dir_all(&full_path) {
        Ok(_) => api_json("created"),
        Err(e) => api_err(&format!("Failed to create directory: {}", e)),
    }
}

async fn delete_handler(Query(query): Query<FileQuery>) -> impl IntoResponse {
    let path = normalize_path(query.path.as_deref().unwrap_or(""));
    
    if !path.exists() {
        return api_err("Path not found");
    }
    
    let result = if path.is_dir() {
        fs::remove_dir_all(&path)
    } else {
        fs::remove_file(&path)
    };
    
    match result {
        Ok(_) => api_json("deleted"),
        Err(e) => api_err(&format!("Failed to delete: {}", e)),
    }
}

async fn rename_handler(Json(payload): Json<FileOperation>) -> impl IntoResponse {
    let path = normalize_path(&payload.path);
    let dest = payload.dest.as_deref().unwrap_or("");
    let dest_path = normalize_path(dest);
    
    if !path.exists() {
        return api_err("Source not found");
    }
    
    if dest_path.exists() {
        return api_err("Destination already exists");
    }
    
    match fs::rename(&path, &dest_path) {
        Ok(_) => api_json("renamed"),
        Err(e) => api_err(&format!("Failed to rename: {}", e)),
    }
}

async fn copy_handler(Json(payload): Json<FileOperation>) -> impl IntoResponse {
    let path = normalize_path(&payload.path);
    let dest = payload.dest.as_deref().unwrap_or("");
    let dest_path = normalize_path(dest);
    
    if !path.exists() {
        return api_err("Source not found");
    }
    
    if dest_path.exists() {
        return api_err("Destination already exists");
    }
    
    let result = if path.is_dir() {
        copy_dir_all(&path, &dest_path)
    } else {
        if let Some(parent) = dest_path.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                return api_err(&format!("Failed to create parent directories: {}", e));
            }
        }
        fs::copy(&path, &dest_path).map(|_| ())
    };
    
    match result {
        Ok(_) => api_json("copied"),
        Err(e) => api_err(&format!("Failed to copy: {}", e)),
    }
}

fn copy_dir_all(src: &StdPath, dst: &StdPath) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_all(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

async fn upload_handler(mut multipart: Multipart) -> impl IntoResponse {
    let mut upload_dir = None;
    let mut files_saved = 0;
    
    while let Some(field) = multipart.next_field().await.ok().flatten() {
        let name = field.name().unwrap_or("").to_string();
        let filename = field.file_name().unwrap_or("").to_string();
        
        if name == "dir" {
            upload_dir = Some(filename);
            continue;
        }
        
        if filename.is_empty() { continue; }
        
        let data = match field.bytes().await {
            Ok(d) => d,
            Err(_) => continue,
        };
        
        let dir = upload_dir.as_deref().unwrap_or(".");
        let dest_path = normalize_path(dir).join(&filename);
        
        if let Some(parent) = dest_path.parent() {
            if let Err(_) = fs::create_dir_all(parent) { continue; }
        }
        
        if fs::write(&dest_path, &data).is_ok() {
            files_saved += 1;
        }
    }
    
    api_json(serde_json::json!({ "uploaded": files_saved }))
}

async fn download_handler(Query(query): Query<FileQuery>) -> impl IntoResponse {
    let path = normalize_path(query.path.as_deref().unwrap_or(""));
    
    if !path.exists() || path.is_dir() {
        return (StatusCode::NOT_FOUND, "File not found").into_response();
    }
    
    let filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let content = match fs::read(&path) {
        Ok(c) => c,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, "Failed to read file").into_response(),
    };
    
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{}\"", filename).parse().unwrap(),
    );
    headers.insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().unwrap(),
    );
    
    (headers, content).into_response()
}

async fn get_info_handler(Query(query): Query<FileQuery>) -> impl IntoResponse {
    let path = normalize_path(query.path.as_deref().unwrap_or(""));
    
    if !path.exists() {
        return api_err("Path not found");
    }
    
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(e) => return api_err(&format!("Failed to get metadata: {}", e)),
    };
    
    let meta_clone = meta.clone();
    let info = serde_json::json!({
        "name": path.file_name().unwrap_or_default().to_string_lossy(),
        "path": path.to_string_lossy(),
        "type": get_file_type(&path),
        "size": if meta.is_file() { format_size(meta.len()) } else { "-".into() },
        "size_bytes": meta.len(),
        "modified": format_modified(meta_clone),
        "permissions": get_permissions(&path),
        "is_editable": meta.is_file() && is_editable(&path),
    });
    
    api_json(info)
}

pub fn file_manager_routes() -> Router<PanelState> {
    Router::new()
        .route("/api/files", get(list_files_handler))
        .route("/api/files/content", get(read_file_handler).put(write_file_handler))
        .route("/api/files/create", post(create_file_handler))
        .route("/api/files/mkdir", post(create_dir_handler))
        .route("/api/files/delete", delete(delete_handler))
        .route("/api/files/rename", post(rename_handler))
        .route("/api/files/copy", post(copy_handler))
        .route("/api/files/upload", post(upload_handler))
        .route("/api/files/download", get(download_handler))
        .route("/api/files/info", get(get_info_handler))
}