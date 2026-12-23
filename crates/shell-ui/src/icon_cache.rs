//! Bounded LRU cache of decoded icons converted into GPUI `RenderImage`s.

use crossbeam_channel::Sender;
use gpui::RenderImage;
use parking_lot::Mutex;
use shell_state::{IconBitmap, IconKey, IconRequest};
use smol_str::SmolStr;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// Icon size requested from the STA icon worker (logical pixels).
pub const ICON_REQUEST_SIZE_PX: u32 = 24;

struct CacheInner {
    capacity: usize,
    entries: HashMap<IconKey, Arc<RenderImage>>,
    /// LRU order: front = least recently used, back = most recently used.
    order: VecDeque<IconKey>,
    /// Keys with an in-flight icon request (prevents duplicate requests).
    pending: HashSet<IconKey>,
    /// Images evicted from the LRU, awaiting `Window::drop_image` reclamation on the UI thread.
    evicted: Vec<Arc<RenderImage>>,
}

/// Bounded LRU icon cache (capacity from `config.icon_cache_capacity`, clamped 32..=1024).
pub struct IconCache {
    inner: Mutex<CacheInner>,
}

impl IconCache {
    /// Creates a cache with the configured capacity (clamped to `32..=1024`).
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.clamp(32, 1024);
        Self {
            inner: Mutex::new(CacheInner {
                capacity,
                entries: HashMap::new(),
                order: VecDeque::new(),
                pending: HashSet::new(),
                evicted: Vec::new(),
            }),
        }
    }

    /// Configured maximum number of cached icons (used by tests and diagnostics).
    #[cfg(test)]
    pub fn capacity(&self) -> usize {
        self.inner.lock().capacity
    }

    /// Current number of cached icons (used by tests and diagnostics).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner.lock().entries.len()
    }

    /// Returns a cached image and marks it as most recently used.
    pub fn get(&self, key: IconKey) -> Option<Arc<RenderImage>> {
        let mut inner = self.inner.lock();
        let image = inner.entries.get(&key).cloned()?;
        if let Some(position) = inner.order.iter().position(|entry| *entry == key) {
            inner.order.remove(position);
        }
        inner.order.push_back(key);
        Some(image)
    }

    /// Returns the cached image for `key`, or requests it from the icon worker once.
    ///
    /// Returns `None` on a cache miss while the request is in flight (or could not be queued).
    pub fn resolve_or_request(
        &self,
        key: IconKey,
        path: &str,
        size_px: u32,
        req_tx: &Sender<IconRequest>,
    ) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.get(key) {
            return Some(image);
        }
        let should_request = {
            let mut inner = self.inner.lock();
            inner.pending.insert(key)
        };
        if should_request {
            let request = IconRequest {
                key,
                path: SmolStr::new(path),
                size_px,
            };
            if req_tx.try_send(request).is_err() {
                self.inner.lock().pending.remove(&key);
            }
        }
        None
    }

    /// Converts a worker `IconBitmap` (premultiplied RGBA8) into a GPUI `RenderImage`.
    ///
    /// GPUI expects BGRA8 byte order, so red and blue channels are swapped while building
    /// the image buffer. Returns `None` for zero-sized or malformed bitmaps.
    pub fn insert_bitmap(&self, bitmap: &IconBitmap) -> Option<Arc<RenderImage>> {
        let width = bitmap.width;
        let height = bitmap.height;
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || bitmap.rgba.len() != expected {
            self.inner.lock().pending.remove(&bitmap.key);
            return None;
        }

        let mut bgra = Vec::with_capacity(expected);
        for pixel in bitmap.rgba.as_chunks::<4>().0 {
            // RGBA -> BGRA (both premultiplied).
            bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
        let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
        let frame = image::Frame::new(buffer);
        let render_image = Arc::new(RenderImage::new(vec![frame]));

        let mut inner = self.inner.lock();
        inner.pending.remove(&bitmap.key);
        if !inner.entries.contains_key(&bitmap.key)
            && inner.entries.len() >= inner.capacity
            && let Some(evicted_key) = inner.order.pop_front()
            && let Some(evicted_image) = inner.entries.remove(&evicted_key)
        {
            // Keep the evicted image so the UI thread can reclaim its atlas entry.
            inner.evicted.push(evicted_image);
        }
        if let Some(position) = inner.order.iter().position(|entry| *entry == bitmap.key) {
            inner.order.remove(position);
        }
        inner.order.push_back(bitmap.key);
        inner.entries.insert(bitmap.key, Arc::clone(&render_image));
        Some(render_image)
    }

    /// Drains images evicted from the LRU cache since the last call.
    ///
    /// The caller (UI thread) passes each image to `Window::drop_image` / `App::drop_image`
    /// after this method returns; the cache mutex is not held during atlas reclamation.
    pub fn take_evicted(&self) -> Vec<Arc<RenderImage>> {
        core::mem::take(&mut self.inner.lock().evicted)
    }

    /// Number of in-flight icon requests (used by tests).
    #[cfg(test)]
    pub fn pending_count(&self) -> usize {
        self.inner.lock().pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(key: u64, width: u32, height: u32) -> IconBitmap {
        let pixel_count = (width as usize) * (height as usize);
        let mut rgba = Vec::with_capacity(pixel_count * 4);
        for _ in 0..pixel_count {
            rgba.extend_from_slice(&[10, 20, 30, 255]);
        }
        IconBitmap {
            key: IconKey(key),
            width,
            height,
            rgba: Arc::from(rgba.into_boxed_slice()),
        }
    }

    #[test]
    fn capacity_is_clamped_to_documented_bounds() {
        assert_eq!(IconCache::new(0).capacity(), 32);
        assert_eq!(IconCache::new(256).capacity(), 256);
        assert_eq!(IconCache::new(99_999).capacity(), 1024);
    }

    #[test]
    fn insert_get_and_lru_eviction() {
        let cache = IconCache::new(32);
        for key in 0..32u64 {
            assert!(cache.insert_bitmap(&bitmap(key, 2, 2)).is_some());
        }
        assert_eq!(cache.len(), 32);
        // Touch key 0 so key 1 becomes the least recently used entry.
        assert!(cache.get(IconKey(0)).is_some());
        assert!(cache.insert_bitmap(&bitmap(100, 2, 2)).is_some());
        assert_eq!(cache.len(), 32);
        assert!(
            cache.get(IconKey(1)).is_none(),
            "LRU entry should be evicted"
        );
        assert!(
            cache.get(IconKey(0)).is_some(),
            "touched entry should remain"
        );
        assert!(cache.get(IconKey(100)).is_some());
        // Exactly the evicted key is queued for GPUI atlas reclamation, then the queue empties.
        let evicted = cache.take_evicted();
        assert_eq!(evicted.len(), 1);
        assert!(cache.take_evicted().is_empty());
        // No eviction happens below capacity.
        let small = IconCache::new(32);
        for key in 0..10u64 {
            assert!(small.insert_bitmap(&bitmap(key, 2, 2)).is_some());
        }
        assert!(small.take_evicted().is_empty());
    }

    #[test]
    fn duplicate_requests_are_suppressed_until_bitmap_arrives() {
        let cache = IconCache::new(64);
        let (tx, rx) = crossbeam_channel::bounded(8);
        assert!(
            cache
                .resolve_or_request(IconKey(5), r"C:\Windows\notepad.exe", 24, &tx)
                .is_none()
        );
        // Second miss while pending must not enqueue another request.
        assert!(
            cache
                .resolve_or_request(IconKey(5), r"C:\Windows\notepad.exe", 24, &tx)
                .is_none()
        );
        assert_eq!(rx.len(), 1);
        assert_eq!(cache.pending_count(), 1);

        let inserted = cache.insert_bitmap(&bitmap(5, 2, 2));
        assert!(inserted.is_some());
        assert_eq!(cache.pending_count(), 0);
        // Subsequent lookups hit the cache without sending anything.
        assert!(
            cache
                .resolve_or_request(IconKey(5), r"C:\Windows\notepad.exe", 24, &tx)
                .is_some()
        );
        assert_eq!(rx.len(), 1);
    }

    #[test]
    fn malformed_bitmaps_are_rejected_and_clear_pending() {
        let cache = IconCache::new(64);
        let (tx, _rx) = crossbeam_channel::bounded(8);
        let _ = cache.resolve_or_request(IconKey(7), "bad.exe", 24, &tx);
        let bad = IconBitmap {
            key: IconKey(7),
            width: 4,
            height: 4,
            rgba: Arc::from([0u8; 8].as_slice()),
        };
        assert!(cache.insert_bitmap(&bad).is_none());
        assert_eq!(cache.pending_count(), 0);
    }
}
