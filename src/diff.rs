use std::path::Path;

use image::RgbaImage;
use takumi::prelude::Bitmap;

/// Per-channel difference above which a pixel counts as different.
const CHANNEL_TOLERANCE: i16 = 8;

pub struct Comparison {
    pub ratio: f64,
    pub diff_image: RgbaImage,
}

/// Compare a rendered bitmap with a reference image of the same size.
pub fn compare(bitmap: &Bitmap, reference: &Path) -> Result<Comparison, String> {
    let decoded = image::open(reference)
        .map_err(|e| format!("cannot read reference image {}: {e}", reference.display()))?
        .to_rgba8();

    let (width, height) = (bitmap.width(), bitmap.height());
    if decoded.width() != width || decoded.height() != height {
        return Err(format!(
            "size_mismatch: rendered {}x{} but reference {} is {}x{}",
            width,
            height,
            reference.display(),
            decoded.width(),
            decoded.height()
        ));
    }

    let rendered = bitmap.as_raw();
    let reference_pixels = decoded.as_raw();
    let total = (width as u64) * (height as u64);
    let mut differing: u64 = 0;
    let mut diff_buffer = vec![0u8; (width as usize) * (height as usize) * 4];

    for (index, (a, b)) in rendered
        .as_chunks::<4>()
        .0
        .iter()
        .zip(reference_pixels.as_chunks::<4>().0)
        .enumerate()
    {
        let differs = (0..4).any(|channel| {
            (i16::from(a[channel]) - i16::from(b[channel])).abs() > CHANNEL_TOLERANCE
        });

        let offset = index * 4;
        if differs {
            differing += 1;
            diff_buffer[offset] = 255;
            diff_buffer[offset + 1] = 0;
            diff_buffer[offset + 2] = 0;
            diff_buffer[offset + 3] = 255;
        } else {
            let luma =
                (0.299 * f32::from(b[0]) + 0.587 * f32::from(b[1]) + 0.114 * f32::from(b[2]))
                    * 0.35;
            let gray = luma.round() as u8;
            diff_buffer[offset] = gray;
            diff_buffer[offset + 1] = gray;
            diff_buffer[offset + 2] = gray;
            diff_buffer[offset + 3] = 255;
        }
    }

    let diff_image = RgbaImage::from_raw(width, height, diff_buffer)
        .ok_or_else(|| "failed to build diff image".to_string())?;

    Ok(Comparison {
        ratio: if total == 0 {
            0.0
        } else {
            differing as f64 / total as f64
        },
        diff_image,
    })
}

pub fn save_diff(image: &RgbaImage, out: &Path) -> Result<(), String> {
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create directory {}: {e}", parent.display()))?;
    }
    image
        .save(out)
        .map_err(|e| format!("cannot write diff image {}: {e}", out.display()))
}
