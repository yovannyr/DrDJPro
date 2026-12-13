//! Editing stays on the UI thread. File selection, image decoding and profile writes do not.
use super::*;
use crate::{broadcast::Placement, BroadcastLayer};
use std::io::Read;

pub(super) struct Thumbnail {
    path: String,
    pixels: image::RgbaImage,
}

impl Thumbnail {
    pub(super) fn load(path: String) -> Result<Self, String> {
        let file = std::fs::File::open(broadcast::logo_path(&path)?)
            .map_err(|_| "Cannot read the PNG logo.")?;
        let mut bytes = Vec::new();
        file.take((4 << 20) + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read the PNG logo.")?;
        if bytes.len() > 4 << 20 {
            return Err("Choose a local PNG logo under 4 MiB.".into());
        }
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(128 << 20);
        reader.limits(limits);
        let image = reader.decode().map_err(|_| "Cannot read the PNG logo.")?;
        Ok(Self {
            path,
            pixels: image.thumbnail(384, 240).into_rgba8(),
        })
    }

    pub(super) fn apply(self, d: &BroadcastDialog<'_>) {
        let mut pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(
            self.pixels.width(),
            self.pixels.height(),
        );
        pixels
            .make_mut_bytes()
            .copy_from_slice(self.pixels.as_raw());
        d.set_logo_image(slint::Image::from_rgba8(pixels));
        d.set_loaded_logo(self.path.as_str().into());
        d.set_logo(self.path.into());
    }
}

pub(super) fn layers(d: &BroadcastDialog<'_>) -> Result<[Placement; 5], String> {
    let model = d.get_layers();
    let mut result = [Placement {
        x: 0,
        y: 0,
        size: 1,
        opacity: 100,
        visible: false,
    }; 5];
    for (i, p) in result.iter_mut().enumerate() {
        let row = model.row_data(i).ok_or("Wait for the broadcast profile.")?;
        *p = Placement {
            x: row.left_pct as u32,
            y: row.top_pct as u32,
            size: row.scale as u32,
            opacity: row.alpha as u32,
            visible: row.shown,
        };
        if !p.valid() {
            return Err("Invalid broadcast settings.".into());
        }
    }
    Ok(result)
}

pub(super) fn populate(d: &BroadcastDialog<'_>, config: &Config) {
    d.set_loaded_logo(Default::default());
    d.set_logo_image(Default::default());
    let rows = (0..5)
        .map(|i| {
            let p = config.placement(i);
            BroadcastLayer {
                left_pct: p.x as i32,
                top_pct: p.y as i32,
                scale: p.size as i32,
                alpha: p.opacity as i32,
                shown: p.visible,
            }
        })
        .collect::<Vec<_>>();
    d.set_layers(Rc::new(VecModel::from(rows)).into());
    select(d, 0);
}

fn select(d: &BroadcastDialog<'_>, index: i32) {
    if let Some(row) = d.get_layers().row_data(index as usize) {
        d.set_selected_layer(index);
        d.set_left_pct(row.left_pct);
        d.set_top_pct(row.top_pct);
        d.set_font_pct(row.scale);
        d.set_alpha_pct(row.alpha);
        d.set_shown(row.shown);
    }
}

// Only explicit web links from the DJ's own overlay are interactive.
fn links(text: &str) -> Vec<&str> {
    text.split_whitespace()
        .filter(|s| {
            (s.starts_with("https://") || s.starts_with("http://"))
                && !s.contains('\\')
                && url::Url::parse(s).is_ok_and(|url| {
                    url.has_host() && url.username().is_empty() && url.password().is_none()
                })
        })
        .take(8)
        .collect()
}

pub(super) fn wire(controller: &Rc<AudioController>, ui: &AppWindow) {
    let d = ui.global::<BroadcastDialog>();
    let view = ui.as_weak();
    d.on_select_layer(move |index| {
        if let Some(ui) = view.upgrade() {
            select(&ui.global::<BroadcastDialog>(), index);
        }
    });
    let view = ui.as_weak();
    d.on_adjust(move |i, x, y, size, alpha, shown| {
        let Some(ui) = view.upgrade() else { return };
        let d = ui.global::<BroadcastDialog>();
        if d.get_busy() || d.get_active() || !(0..5).contains(&i) {
            return;
        }
        d.get_layers().set_row_data(
            i as usize,
            BroadcastLayer {
                left_pct: x.clamp(0, 95),
                top_pct: y.clamp(0, 95),
                scale: size.clamp(1, 12),
                alpha: alpha.clamp(0, 100),
                shown,
            },
        );
        select(&d, i);
    });
    let weak = Rc::downgrade(controller);
    d.on_commit_layers(move || {
        let Some(c) = weak.upgrade() else { return };
        let Some(ui) = c.ui.upgrade() else { return };
        let d = ui.global::<BroadcastDialog>();
        if d.get_active() || d.get_busy() {
            return;
        }
        let mut state = c.broadcasting.borrow_mut();
        let Some(path) = state.profile.clone() else {
            return;
        };
        let result = layers(&d).and_then(|layers| {
            state.request(&d, move || {
                catalog::save_layers(&path, layers)?;
                Ok(Reply::Status("Overlay layout saved"))
            })
        });
        if let Err(e) = result {
            d.set_status(tr(&e).into());
        }
    });
    let weak = Rc::downgrade(controller);
    d.on_choose_logo(move |browse| {
        let Some(c) = weak.upgrade() else { return };
        let Some(ui) = c.ui.upgrade() else { return };
        let d = ui.global::<BroadcastDialog>();
        if d.get_active() || d.get_busy() {
            return;
        }
        let picker = browse.then(|| ui.file_dialog().add_filter("PNG", &["png"]));
        let current = d.get_logo().to_string();
        let result = c.broadcasting.borrow_mut().request(&d, move || {
            let path = if let Some(picker) = picker {
                let Some(path) = picker.pick_file() else {
                    return Ok(Reply::Logo(None));
                };
                path.into_os_string()
                    .into_string()
                    .map_err(|_| "Cannot read the PNG logo.")?
            } else {
                current
            };
            Thumbnail::load(path).map(|image| Reply::Logo(Some(image)))
        });
        if let Err(e) = result {
            d.set_status(tr(&e).into());
        }
    });
    d.on_links(|text| {
        let rows: Vec<slint::SharedString> = links(&text).into_iter().map(Into::into).collect();
        Rc::new(VecModel::from(rows)).into()
    });
    let view = ui.as_weak();
    d.on_open_link(move |link| {
        let Some(ui) = view.upgrade() else { return };
        let d = ui.global::<BroadcastDialog>();
        if links(&d.get_social()).contains(&link.as_str())
            && webbrowser::open(link.as_str()).is_err()
        {
            d.set_status(tr("Could not open your browser").into());
        }
    });
    let view = ui.as_weak();
    d.on_include_links(move || {
        let Some(ui) = view.upgrade() else { return };
        let d = ui.global::<BroadcastDialog>();
        let mut description = d.get_description().to_string();
        for link in links(&d.get_social()) {
            if description.split_whitespace().any(|s| s == link) {
                continue;
            }
            if !description.is_empty() {
                description.push(' ');
            }
            description.push_str(link);
        }
        if description.len() > 2048 {
            d.set_status(tr("Description too long").into());
        } else {
            d.set_description(description.into());
            d.set_status(tr("Links added to the draft description").into());
        }
    });
}
