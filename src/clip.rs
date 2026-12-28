//! Reading an image from the system clipboard without blocking the window.

use std::sync::mpsc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(1);

/// Return the image currently copied to the system clipboard, or `None` when
/// there is no image or the clipboard cannot be read quickly.
pub fn image() -> Option<image::RgbaImage> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("clip-image".into())
        .spawn(move || {
            let res = std::panic::catch_unwind(read_clipboard_image)
                .ok()
                .flatten();
            let _ = tx.send(res);
        });
    rx.recv_timeout(TIMEOUT).ok().flatten()
}

fn read_clipboard_image() -> Option<image::RgbaImage> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let data = cb.get_image().ok()?;
    let w = u32::try_from(data.width).ok()?;
    let h = u32::try_from(data.height).ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let bytes = data.bytes.into_owned();
    image::RgbaImage::from_raw(w, h, bytes)
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    #[test]
    fn extra_image_formats_roundtrip() {
        let mut img = RgbaImage::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                img.put_pixel(x, y, Rgba([220, 40, 80, 255]));
            }
        }
        let dyn_img = DynamicImage::ImageRgba8(img);

        let formats = [
            ("bmp", ImageFormat::Bmp),
            ("gif", ImageFormat::Gif),
            ("tiff", ImageFormat::Tiff),
            ("webp", ImageFormat::WebP),
        ];

        for (ext, fmt) in formats {
            assert_eq!(ImageFormat::from_extension(ext), Some(fmt));
            let mut buf = Vec::new();
            dyn_img
                .write_to(&mut Cursor::new(&mut buf), fmt)
                .unwrap_or_else(|e| panic!("falha ao gravar {ext}: {e}"));
            let loaded = image::load_from_memory(&buf)
                .unwrap_or_else(|e| panic!("falha ao ler {ext}: {e}"));
            assert_eq!(loaded.width(), 4, "largura {ext}");
            assert_eq!(loaded.height(), 4, "altura {ext}");
        }
    }
}
