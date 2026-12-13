use iced::{Size, widget::image};

pub struct Aurora {
    pub handle: image::Handle,
}

impl Aurora {
    pub fn new(dark: bool) -> Self {
        let bytes: &[u8] = if dark {
            include_bytes!("../assets/aurora-dark.png")
        } else {
            include_bytes!("../assets/aurora-light.png")
        };
        let (width, height, rgba) =
            crate::backend::image_rgba(bytes).expect("bundled Miravryn aurora must be a valid PNG");
        Self {
            handle: image::Handle::from_rgba(width, height, rgba),
        }
    }

    pub fn sampler(&self, window: Size) -> impl Fn(f32, f32) -> [f32; 3] + '_ {
        // Match the Cover transform of the full-window image before displacing the sample.
        let image::Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } = &self.handle
        else {
            unreachable!("aurora images are decoded at load time");
        };
        let (width, height) = (*width, *height);
        let scale = (window.width / width as f32).max(window.height / height as f32);
        let left = (window.width - scale * width as f32) * 0.5;
        let top = (window.height - scale * height as f32) * 0.5;
        move |x, y| {
            let x = ((x - left) / scale).clamp(0.0, width as f32 - 1.0);
            let y = ((y - top) / scale).clamp(0.0, height as f32 - 1.0);
            let i = x as u32;
            let j = y as u32;
            let at = |x: u32, y: u32, channel: usize| {
                f32::from(pixels[(4 * (y * width + x)) as usize + channel]) / 255.0
            };
            let right = (i + 1).min(width - 1);
            let bottom = (j + 1).min(height - 1);
            let fx = x.fract();
            let fy = y.fract();
            std::array::from_fn(|c| {
                let upper = at(i, j, c) * (1.0 - fx) + at(right, j, c) * fx;
                let lower = at(i, bottom, c) * (1.0 - fx) + at(right, bottom, c) * fx;
                upper * (1.0 - fy) + lower * fy
            })
        }
    }
}
