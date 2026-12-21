//! Output preview: each page as it separates, drawn on the canvas in place of
//! the canvas's own painting, so blend modes, shadows cast by text and
//! images, overprinting and every effect output draws show as they print.
//! The canvas otherwise paints items one by one and cannot blend them with
//! what lies beneath.
use std::sync::Arc;

use schist_layout::{pasteboard::Pasteboard, LayoutDocument, Rect};
use schist_separation::{cmyk_to_rgb, separate_page, GraphicSource, OutputSettings};

/// The previews last drawn, kept while the document, zoom and fonts stay put.
#[derive(Default)]
pub(super) struct PreviewCache {
    document: Option<LayoutDocument>,
    resolution: f32,
    fonts: usize,
    pages: Vec<(usize, Arc<gpui::RenderImage>)>,
}

impl super::DesignState {
    /// Each page of `plan` as it separates, with the bleed rectangle it
    /// covers, rendered a pixel to the canvas unit.
    pub fn output_previews(&self, plan: &Pasteboard) -> Vec<(Rect, Arc<gpui::RenderImage>)> {
        let resolution = (72.0 * self.view.scale).clamp(36.0, 600.0);
        let fonts = schist_text_engine::font_revision();
        let mut cache = self.preview_cache.borrow_mut();
        if cache.document.as_ref() != Some(&self.document)
            || cache.resolution != resolution
            || cache.fonts != fonts
        {
            *cache = PreviewCache {
                document: Some(self.document.clone()),
                resolution,
                fonts,
                pages: Vec::new(),
            };
        }
        plan.pages
            .iter()
            .filter_map(|page| {
                let index = page.page.page;
                let image = match cache.pages.iter().find(|(i, _)| *i == index) {
                    Some((_, image)) => image.clone(),
                    None => {
                        let pixels = render(&self.document, index, resolution, &*self.graphics)?;
                        let image = super::graphics::render_image(pixels);
                        cache.pages.push((index, image.clone()));
                        image
                    }
                };
                Some((page.page.bleed, image))
            })
            .collect()
    }
}

/// Page `page` of `doc` as it separates, bleed included, its composite inks
/// shown as the separations preview shows them.
pub(super) fn render(
    doc: &LayoutDocument,
    page: usize,
    resolution: f32,
    graphics: &dyn GraphicSource,
) -> Option<image::RgbaImage> {
    let mut settings = OutputSettings::at(resolution);
    settings.include_bleed = true;
    settings.include_composite = true;
    render_with_settings(doc, page, settings, graphics)
}

/// Prefer InDesign's saved artwork, including any fonts or links that
/// aren't available here. Otherwise composite just the first visible page.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn gallery_cover(
    mut file: impl std::io::Read + std::io::Seek,
    edge: u32,
) -> Option<schist_preview::Preview> {
    use super::graphics::{Graphic, Graphics};
    use schist_plugin_api::LayoutCodecPlugin;
    use schist_preview::{Preview, Source};
    use std::io::Read;

    fn decode(data: &[u8]) -> Option<image::RgbaImage> {
        let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        Some(reader.decode().ok()?.into_rgba8())
    }

    let fit = |cover, source| {
        let image = image::DynamicImage::ImageRgba8(cover)
            .thumbnail(edge, edge)
            .into_rgba8();
        Preview {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
            source,
        }
    };
    if let Some(cover) =
        schist_codec_indd::database::first_page_jpeg(&mut file).and_then(|jpeg| decode(&jpeg))
    {
        return Some(fit(cover, Source::Embedded));
    }
    // The gallery decodes several files concurrently. A full import is
    // limited to small documents, even when a folder contains huge books.
    const MAX_IMPORT: u64 = 128 * 1024 * 1024;
    if file.seek(std::io::SeekFrom::End(0)).ok()? > MAX_IMPORT {
        return None;
    }
    file.rewind().ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT).read_to_end(&mut bytes).ok()?;
    let codec: &dyn LayoutCodecPlugin = if schist_codec_indd::InddCodec.probe(&bytes) {
        &schist_codec_indd::InddCodec
    } else {
        &schist_codec_idml::IdmlCodec
    };
    let (doc, _) = codec.read_layout(&bytes).ok()?;
    let index = doc.pages.iter().position(|page| !page.hidden).unwrap_or(0);
    let page = doc.pages.get(index)?;
    if ![page.width, page.height]
        .into_iter()
        .all(|n| n.is_finite() && n > 0.)
    {
        return None;
    }
    // Never follow links from an unopened file. Decode only embedded art
    // used on this page and bound the worker's resident image data.
    let mut graphics = Graphics::default();
    if !doc.assets.is_empty() {
        let mut remaining = 8 * 1024 * 1024usize;
        for object in doc.page_artwork(
            index,
            schist_layout::Rect::new(0., 0., page.width, page.height),
        ) {
            let schist_layout::LayoutObject::GraphicFrame { link, .. } = &object.object else {
                continue;
            };
            if graphics.sources.contains_key(&link.path) {
                continue;
            }
            let Some(pixels) = doc.assets.get(&link.path).and_then(|data| decode(data)) else {
                continue;
            };
            let count = pixels.len() / 4;
            if count > remaining {
                continue;
            }
            remaining -= count;
            graphics.sources.insert(
                link.path.clone(),
                Ok(Arc::new(Graphic::new(pixels, 72., None))),
            );
        }
    }
    // Supersample small type, then downsample once to the gallery cache size.
    let settings = OutputSettings {
        resolution_dpi: (144.0 * edge as f32 / page.width.max(page.height)).min(144.0),
        include_bleed: false,
        include_composite: true,
    };
    let image = render_with_settings(&doc, index, settings, &graphics)?;
    Some(fit(image, Source::Composited))
}

fn render_with_settings(
    doc: &LayoutDocument,
    page: usize,
    settings: OutputSettings,
    graphics: &dyn GraphicSource,
) -> Option<image::RgbaImage> {
    let separated = separate_page(doc, page, settings, graphics)?;
    let rect = separated.separation.rect();
    let (width, height) = (rect.width().max(0) as u32, rect.height().max(0) as u32);
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 40_000_000 {
        return None;
    }
    let composite = separated.separation.composite();
    let mut pixels = image::RgbaImage::new(width, height);
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let rgb = cmyk_to_rgb(composite.at(rect.left + x as i32, rect.top + y as i32));
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        *pixel = image::Rgba([channel(rgb[0]), channel(rgb[1]), channel(rgb[2]), 255]);
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use schist_layout::{
        authoring, effects::BlendMode, History, Ink, LayoutObject, Page, PaintTints,
    };

    fn rectangle(doc: &mut LayoutDocument, area: Rect, ink: Ink) -> schist_layout::ObjectId {
        let id = authoring::shape(
            doc,
            &mut History::default(),
            0,
            area,
            authoring::ShapeKind::Rectangle,
            authoring::Paint::none(),
        )
        .unwrap();
        let object = doc.objects.iter_mut().find(|o| o.id == id).unwrap();
        let LayoutObject::Shape { path, .. } = &object.object else {
            unreachable!()
        };
        object.object = LayoutObject::Shape {
            path: path.clone(),
            fill: Some(ink),
            stroke: None,
            stroke_width: 0.0,
            fill_overprint: false,
            stroke_overprint: false,
            tints: PaintTints::default(),
        };
        id
    }

    #[test]
    fn the_preview_shows_what_the_canvas_cannot() {
        let mut doc = LayoutDocument::new(vec![Page::new("1", 200.0, 100.0)]);
        rectangle(
            &mut doc,
            Rect::new(0.0, 0.0, 200.0, 100.0),
            Ink::cmyk("Cyan", [1.0, 0.0, 0.0, 0.0]),
        );
        let top = rectangle(
            &mut doc,
            Rect::new(50.0, 25.0, 100.0, 50.0),
            Ink::cmyk("Magenta", [0.0, 1.0, 0.0, 0.0]),
        );
        let pixel = |doc: &LayoutDocument| {
            let image = render(doc, 0, 72.0, &schist_separation::NoGraphics).unwrap();
            assert_eq!((image.width(), image.height()), (200, 100));
            image.get_pixel(100, 50).0
        };
        // Normal: magenta knocks the cyan out.
        assert_eq!(pixel(&doc), [255, 0, 255, 255]);
        // Multiply keeps the cyan beneath: blue, as it prints.
        doc.objects
            .iter_mut()
            .find(|o| o.id == top)
            .unwrap()
            .appearance
            .blend_mode = Some(BlendMode::Multiply);
        assert_eq!(pixel(&doc), [0, 0, 255, 255]);
    }
}
