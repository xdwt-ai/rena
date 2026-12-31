//! `#192` 跨平台页缓存释放提示（Linux/Android/FreeBSD `posix_fadvise`、Unix 页对齐 `madvise`；其余平台空操作）

#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
use std::fs::File;

pub(crate) const LIVE_COLD_SEGMENT_ADVISE_MIN_BYTES: u64 = 64 * 1024 * 1024;

/// 向内核提示已同步完成的 `.tmp`/冷写文件页不再保留于页缓存（仅 Linux/Android/FreeBSD 生效，macOS 等走空操作）
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
pub(crate) fn advise_file_dontneed(file: &File) {
    use std::os::unix::io::AsRawFd;
    unsafe {
        let _ = libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
pub(crate) fn advise_file_dontneed(_file: &std::fs::File) {}

/// 仅当实时只读冷段体积达到阈值（默认 `64 MiB`）时才向内核提示 `POSIX_FADV_DONTNEED`，
/// 防止热点小段刚落盘就被清出 OS 页缓存而在随后的 `mmap` 读路径上触发主缺页回归。
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
pub(crate) fn advise_file_dontneed_if_large(file: &File, min_bytes: u64) {
    if file
        .metadata()
        .map(|m| m.len() >= min_bytes)
        .unwrap_or(false)
    {
        advise_file_dontneed(file);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
pub(crate) fn advise_file_dontneed_if_large(_file: &std::fs::File, _min_bytes: u64) {}

/// 对只读 `mmap` 映射窗按系统页大小对齐后触发 `MADV_DONTNEED`，释放扫描冷页 RSS
///
/// # Safety
/// 调用方须保证 `[ptr, ptr + len)` 为仍然存活的 `MAP_SHARED` 只读映射切片。
#[cfg(unix)]
pub(crate) fn advise_mmap_dontneed(ptr: *mut u8, len: usize) {
    if len == 0 || ptr.is_null() {
        return;
    }
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page_size <= 0 {
        return;
    }
    let ps = page_size as usize;
    let addr = ptr as usize;
    let aligned_addr = addr & !(ps - 1);
    let end = addr.saturating_add(len);
    let aligned_len = end.saturating_sub(aligned_addr);
    if aligned_len > 0 {
        unsafe {
            let _ = libc::madvise(
                aligned_addr as *mut libc::c_void,
                aligned_len,
                libc::MADV_DONTNEED,
            );
        }
    }
}

#[cfg(not(unix))]
#[allow(dead_code)]
pub(crate) fn advise_mmap_dontneed(_ptr: *mut u8, _len: usize) {}
