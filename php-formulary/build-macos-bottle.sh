#!/usr/bin/env bash
#
# LarvaPHP macOS Bottle Builder
# Xây dựng bản prebuilt (bottle) cho macOS với PHP 8.3+
# Chỉ hỗ trợ macOS (darwin)
#
# Sử dụng: ./build-macos-bottle.sh [version]
#

set -euo pipefail

#=======================================================================
# Cấu hình
#=======================================================================
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
BUILD_DIR="${PROJECT_DIR}/target/release"
BOTTLE_DIR="${PROJECT_DIR}/bottle"
VERSION="${1:-1.15.0}"
PHP_MIN_VERSION="8.3.0"
PLATFORM="$(uname -s)-$(uname -m)"
BOTTLE_NAME="larvaphp-${VERSION}-${PLATFORM}.tar.gz"

# Màu output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

log_info()  { echo -e "${BLUE}[INFO]${NC}  $*"; }
log_ok()    { echo -e "${GREEN}[OK]${NC}   $*"; }
log_warn()  { echo -e "${YELLOW}[WARN]${NC} $*"; }
log_error() { echo -e "${RED}[ERROR]${NC} $*" >&2; }

#=======================================================================
# Kiểm tra môi trường
#=======================================================================
check_macos() {
    if [[ "$(uname -s)" != "Darwin" ]]; then
        log_error "Script chỉ hỗ trợ macOS. Hiện tại: $(uname -s)"
        exit 1
    fi
    log_ok "Phát hiện macOS $(uname -m)"
}

check_cargo() {
    if ! command -v cargo &>/dev/null; then
        log_error "Cargo không được cài đặt. Vui lòng cài đặt Rust: https://rustup.rs/"
        exit 1
    fi
    log_ok "Cargo: $(cargo --version)"
}

check_php() {
    log_info "Kiểm tra PHP 8.3+..."
    if command -v php &>/dev/null; then
        local php_version
        php_version=$(php -v 2>/dev/null | head -1 | grep -oP '\d+\.\d+\.\d+' || echo "unknown")
        log_info "PHP hiện tại: ${php_version}"
        
        # So sánh phiên bản
        if php -r "exit(version_compare(PHP_VERSION, '${PHP_MIN_VERSION}', '<') ? 1 : 0);" 2>/dev/null; then
            log_error "PHP ${PHP_MIN_VERSION}+ là yêu cầu tối thiểu. Hiện tại: ${php_version}"
            exit 1
        fi
        log_ok "PHP phiên bản hợp lệ (>= ${PHP_MIN_VERSION})"
    else
        log_warn "PHP CLI không tìm thấy. Bottle sẽ không bao gồm PHP runtime."
        log_warn "Vui lòng cài đặt PHP 8.3+: brew install php@8.3"
    fi
}

#=======================================================================
# Build LarvaPHP
#=======================================================================
build_larvaphp() {
    log_info "Build LarvaPHP release (embedded PHP)..."
    
    cd "${PROJECT_DIR}"
    
    # Build với embedded feature
    cargo build --release --features embedded --bin larva-php 2>&1 | {
        while IFS= read -r line; do
            echo "  $line"
        done
    }
    
    if [[ ! -f "${BUILD_DIR}/larva-php" ]]; then
        log_error "Build thất bại: ${BUILD_DIR}/larva-php không tìm thấy"
        exit 1
    fi
    
    log_ok "Build thành công: ${BUILD_DIR}/larva-php"
    
    # Hiển thị kích thước binary
    local size
    size=$(du -h "${BUILD_DIR}/larva-php" | cut -f1)
    log_info "Kích thước binary: ${size}"
}

#=======================================================================
# Tạo cấu trúc bottle
#=======================================================================
create_bottle_structure() {
    log_info "Tạo cấu trúc bottle..."
    
    rm -rf "${BOTTLE_DIR}"
    mkdir -p "${BOTTLE_DIR}/bin"
    mkdir -p "${BOTTLE_DIR}/etc/larvaphp"
    mkdir -p "${BOTTLE_DIR}/share/larvaphp/php-formulary"
    mkdir -p "${BOTTLE_DIR}/share/doc/larvaphp"
    
    # Copy binary
    cp "${BUILD_DIR}/larva-php" "${BOTTLE_DIR}/bin/larva-php"
    chmod +x "${BOTTLE_DIR}/bin/larva-php"
    
    # Copy php.ini
    if [[ -f "${SCRIPT_DIR}/php.ini" ]]; then
        cp "${SCRIPT_DIR}/php.ini" "${BOTTLE_DIR}/etc/larvaphp/php.ini"
        log_ok "Copy php.ini"
    fi
    
    # Copy php-formulary
    if [[ -d "${SCRIPT_DIR}" ]]; then
        cp -r "${SCRIPT_DIR}/." "${BOTTLE_DIR}/share/larvaphp/php-formulary/"
        # Loại bỏ bottle dir nếu có trong formulary
        rm -rf "${BOTTLE_DIR}/share/larvaphp/php-formulary/bottle" 2>/dev/null || true
        log_ok "Copy php-formulary templates"
    fi
    
    # Copy docs
    if [[ -d "${PROJECT_DIR}/docs" ]]; then
        cp "${PROJECT_DIR}/docs/litespeed-cache.md" "${BOTTLE_DIR}/share/doc/larvaphp/" 2>/dev/null || true
        cp "${PROJECT_DIR}/docs/embedded-php.md" "${BOTTLE_DIR}/share/doc/larvaphp/" 2>/dev/null || true
        log_ok "Copy documentation"
    fi
    
    log_ok "Cấu trúc bottle đã tạo tại: ${BOTTLE_DIR}"
}

#=======================================================================
# Tạo uninstall script
#=======================================================================
create_uninstall_script() {
    cat > "${BOTTLE_DIR}/uninstall.sh" << 'UNINSTALL_EOF'
#!/usr/bin/env bash
set -euo pipefail

BIN_DIR="/usr/local/bin"
ETC_DIR="/usr/local/etc/larvaphp"
SHARE_DIR="/usr/local/share/larvaphp"

echo "Gỡ cài đặt LarvaPHP..."

rm -f "${BIN_DIR}/larva-php"
rm -rf "${ETC_DIR}"
rm -rf "${SHARE_DIR}"

echo "Đã gỡ cài đặt LarvaPHP."
UNINSTALL_EOF
    chmod +x "${BOTTLE_DIR}/uninstall.sh"
}

#=======================================================================
# Tạo install script
#=======================================================================
create_install_script() {
    cat > "${BOTTLE_DIR}/install.sh" << 'INSTALL_EOF'
#!/usr/bin/env bash
set -euo pipefail

BOTTLE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="/usr/local/bin"
ETC_DIR="/usr/local/etc/larvaphp"
SHARE_DIR="/usr/local/share/larvaphp"

echo "Cài đặt LarvaPHP từ bottle..."

# Tạo thư mục
mkdir -p "${BIN_DIR}" "${ETC_DIR}" "${SHARE_DIR}"

# Copy binary
cp "${BOTTLE_DIR}/bin/larva-php" "${BIN_DIR}/larva-php"
chmod +x "${BIN_DIR}/larva-php"

# Copy config
if [[ -f "${BOTTLE_DIR}/etc/larvaphp/php.ini" ]]; then
    cp "${BOTTLE_DIR}/etc/larvaphp/php.ini" "${ETC_DIR}/php.ini"
fi

# Copy formulary
cp -r "${BOTTLE_DIR}/share/larvaphp/php-formulary/." "${SHARE_DIR}/"

echo "========================================"
echo "LarvaPHP đã được cài đặt thành công!"
echo "========================================"
echo ""
echo "Binary: ${BIN_DIR}/larva-php"
echo "Config: ${ETC_DIR}/php.ini"
echo "Formulary: ${SHARE_DIR}/php-formulary/"
echo ""
echo "Ví dụ chạy:"
echo "  larva-php --root ${SHARE_DIR}/php-formulary --addr 127.0.0.1:8080"
echo ""
INSTALL_EOF
    chmod +x "${BOTTLE_DIR}/install.sh"
}

#=======================================================================
# Package bottle
#=======================================================================
package_bottle() {
    log_info "Package bottle..."
    
    cd "${PROJECT_DIR}"
    
    # Tạo tarball
    tar -czf "${BOTTLE_NAME}" -C "${PROJECT_DIR}" bottle/
    
    local size
    size=$(du -h "${BOTTLE_NAME}" | cut -f1)
    log_ok "Bottle đã tạo: ${BOTTLE_NAME} (${size})"
    
    # Tạo checksum
    if command -v shasum &>/dev/null; then
        shasum -a 256 "${BOTTLE_NAME}" > "${BOTTLE_NAME}.sha256"
        log_ok "Checksum: ${BOTTLE_NAME}.sha256"
    fi
}

#=======================================================================
# Main
#=======================================================================
main() {
    echo "========================================"
    echo "  LarvaPHP macOS Bottle Builder"
    echo "  Version: ${VERSION}"
    echo "  Platform: ${PLATFORM}"
    echo "========================================"
    echo ""
    
    check_macos
    check_cargo
    check_php
    echo ""
    
    build_larvaphp
    echo ""
    
    create_bottle_structure
    create_uninstall_script
    create_install_script
    echo ""
    
    package_bottle
    echo ""
    
    log_ok "Hoàn tất! Bottle sẵn sàng phân phối."
    log_info "File: ${PROJECT_DIR}/${BOTTLE_NAME}"
}

main "$@"