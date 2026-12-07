//! Windows built-in OCR (Windows.Media.Ocr, Korean) used only to read the zone /
//! region name text near the minimap so the matcher can prioritise routes.

use image::RgbaImage;

#[cfg(windows)]
mod imp {
    use super::RgbaImage;
    use std::cell::RefCell;
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    thread_local! {
        static ENGINE: RefCell<Option<Option<OcrEngine>>> = const { RefCell::new(None) };
    }

    fn engine() -> Option<OcrEngine> {
        ENGINE.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                unsafe {
                    let _ = RoInitialize(RO_INIT_MULTITHREADED);
                }
                let created = Language::CreateLanguage(&HSTRING::from("ko"))
                    .and_then(|lang| OcrEngine::TryCreateFromLanguage(&lang))
                    .or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages())
                    .ok();
                *slot = Some(created);
            }
            slot.as_ref().and_then(|e| e.clone())
        })
    }

    pub fn recognize(img: &RgbaImage) -> Option<String> {
        let eng = engine()?;
        // Upscale 2x: in-game zone text is small; OCR accuracy improves a lot.
        let up = image::imageops::resize(
            img,
            img.width() * 2,
            img.height() * 2,
            image::imageops::FilterType::Triangle,
        );
        let (w, h) = (up.width() as i32, up.height() as i32);
        let mut bgra = up.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let writer = DataWriter::new().ok()?;
        writer.WriteBytes(&bgra).ok()?;
        let buffer = writer.DetachBuffer().ok()?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w, h).ok()?;
        let result = eng.RecognizeAsync(&bitmap).ok()?.get().ok()?;
        let text = result.Text().ok()?.to_string_lossy();
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }
}

#[cfg(windows)]
pub fn recognize_korean(img: &RgbaImage) -> Option<String> {
    imp::recognize(img)
}

#[cfg(not(windows))]
pub fn recognize_korean(_img: &RgbaImage) -> Option<String> {
    None
}

/// Normalise for fuzzy contains-matching (drop whitespace and separators).
pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '·' | '.' | ':' | '-' | '_' | ','))
        .collect()
}
