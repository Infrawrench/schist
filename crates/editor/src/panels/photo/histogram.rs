//! A bounded RGB histogram from the same cached composite as the navigator.
use super::*;
use gpui::PathBuilder;

type Channels = [[f32; 128]; 3];

fn samples(bytes: &[u8]) -> Channels {
    let mut bins = [[0f32; 128]; 3];
    for &[b, g, r, a] in bytes.as_chunks::<4>().0 {
        if a == 0 {
            continue;
        }
        for (channel, value) in bins.iter_mut().zip([r, g, b]) {
            channel[(value / 2) as usize] += 1.;
        }
    }
    // One small triangular filter hides sampling noise. Square-root
    // scaling leaves shadow detail visible alongside a clipped peak.
    let mut peak = 1_f32;
    for channel in &mut bins {
        let raw = *channel;
        for (i, v) in channel.iter_mut().enumerate() {
            *v = (raw[i.saturating_sub(1)] + 2. * raw[i] + raw[(i + 1).min(127)]).sqrt();
            peak = peak.max(*v);
        }
    }
    for v in bins.iter_mut().flatten() {
        *v /= peak;
    }
    bins
}

pub(super) fn histogram(ws: &mut Workspace) -> impl IntoElement {
    let thumbnail = ws.document_thumbnail();
    let cache = &mut ws.photo_view.histogram;
    if let Some(image) = thumbnail {
        if cache.as_ref().is_none_or(|(id, _)| *id != image.id) {
            *cache = image
                .as_bytes(0)
                .map(|bytes| (image.id, Arc::new(samples(bytes))));
        }
    } else {
        *cache = None;
    }
    let data = cache.as_ref().map(|(_, data)| data.clone());
    ws.refresh_exif();
    let exposure = ws
        .exif
        .as_ref()
        .and_then(|(_, exif)| exif.as_ref())
        .map(|exif| {
            [
                exif.iso.map(|iso| tf!("panel.info.iso", iso = iso)),
                exif.aperture.clone(),
                exif.exposure.clone(),
                exif.focal_length.clone(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("   ·   ")
        });
    let caption = exposure.filter(|s| !s.is_empty()).unwrap_or_else(|| {
        ws.doc
            .as_ref()
            .map(|doc| tf!("common.dimensions_px", w = doc.width, h = doc.height))
            .unwrap_or_default()
    });
    div()
        .flex()
        .flex_col()
        .flex_none()
        .px(px(12.))
        .py(px(10.))
        .gap(px(5.))
        .child(
            div()
                .h(px(100.))
                .w_full()
                .rounded(px(5.))
                .overflow_hidden()
                .border_1()
                .border_color(gpui::rgb(palette().panel_edge))
                .bg(gpui::rgb(0x161616))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds: Bounds<Pixels>, _, window, _| {
                            let w = f32::from(bounds.size.width);
                            let h = f32::from(bounds.size.height);
                            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
                            for i in 1..4 {
                                window.paint_quad(gpui::fill(
                                    Bounds {
                                        origin: at(w * i as f32 / 4., 0.),
                                        size: size(px(1.), px(h)),
                                    },
                                    gpui::rgba(0xffffff24),
                                ));
                                window.paint_quad(gpui::fill(
                                    Bounds {
                                        origin: at(0., h * i as f32 / 4.),
                                        size: size(px(w), px(1.)),
                                    },
                                    gpui::rgba(0xffffff10),
                                ));
                            }
                            let Some(channels) = data else { return };
                            for (channel, rgb) in
                                channels.iter().zip([0xff6058u32, 0x64e59c, 0x629aff])
                            {
                                let mut fill = PathBuilder::fill();
                                let mut edge = PathBuilder::stroke(px(0.9));
                                fill.move_to(at(0., h));
                                for (i, value) in channel.iter().enumerate() {
                                    let p = at(w * i as f32 / 127., h - (h - 6.) * value);
                                    fill.line_to(p);
                                    if i == 0 {
                                        edge.move_to(p);
                                    } else {
                                        edge.line_to(p);
                                    }
                                }
                                fill.line_to(at(w, h));
                                fill.close();
                                if let Ok(path) = fill.build() {
                                    window.paint_path(path, gpui::rgba((rgb << 8) | 0x59));
                                }
                                if let Ok(path) = edge.build() {
                                    window.paint_path(path, gpui::rgba((rgb << 8) | 0xdd));
                                }
                            }
                        },
                    )
                    .size_full(),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_size(px(10.5))
                .text_color(gpui::rgb(palette().text_dim))
                .child(div().truncate().child(t("common.rgb")))
                .child(div().truncate().child(caption)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparent_pixels_are_ignored_and_the_channels_are_in_rgb_order() {
        let channels = samples(&[0, 0, 255, 255, 255, 255, 255, 0]);
        assert_eq!(channels[0][127], 1.);
        // Opaque red contributes a zero to both green and blue. The
        // transparent white pixel must not add a second peak at 255.
        for channel in &channels[1..] {
            assert_eq!(channel[0], 1.);
            assert_eq!(channel[127], 0.);
        }
        assert_eq!(channels, samples(&[0, 0, 255, 255]));
        assert!(samples(&[]).iter().flatten().all(|v| *v == 0.));
    }
}
