use std::cell::RefCell;

use iced::{
    Color, Length, Rectangle, Renderer, Size, Theme, Transformation,
    advanced::{
        Layout, Widget,
        image::{self, Renderer as _},
        layout, mouse,
        renderer::{self, Renderer as _},
        widget::{Tree, tree},
    },
};

use crate::{
    app::Message,
    artwork::Aurora,
    style::{Colors, View},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Shape {
    Hero,
    Rail,
    Lens { y: f32, stretch: f32 },
}

struct Optic<'a> {
    aurora: &'a Aurora,
    window: Size,
    colors: Colors,
    shape: Shape,
}

type CachedOptic = RefCell<Option<(Rectangle, Size, bool, Shape, image::Handle)>>;

pub fn glass(aurora: &Aurora, window: Size, colors: Colors, shape: Shape) -> View<'_> {
    View::new(Optic {
        aurora,
        window,
        colors,
        shape,
    })
}

impl Widget<Message, Theme, Renderer> for Optic<'_> {
    fn size(&self) -> Size<Length> {
        Size {
            width: Length::Fill,
            height: Length::Fill,
        }
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<CachedOptic>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(CachedOptic::default())
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let mut bounds = layout.bounds();
        if let Shape::Lens { y, stretch } = self.shape {
            let growth = stretch.abs();
            let trail = if stretch >= 0.0 { 0.70 } else { 0.30 };
            bounds.y += y - 2.0 - growth * trail;
            bounds.height = crate::app::Page::ROW + 4.0 + growth;
        }
        if bounds.width < 2.0 || bounds.height < 2.0 || !bounds.intersects(viewport) {
            return;
        }
        let mut cache = tree.state.downcast_ref::<CachedOptic>().borrow_mut();
        if cache.as_ref().is_none_or(|(r, size, dark, shape, _)| {
            *r != bounds
                || *size != self.window
                || *dark != self.colors.dark
                || *shape != self.shape
        }) {
            let texture = self.raster(bounds);
            *cache = Some((bounds, self.window, self.colors.dark, self.shape, texture));
        }
        let texture = cache.as_ref().expect("material was prepared").4.clone();
        renderer.draw_image(image::Image::new(texture), bounds, *viewport);
    }
}

impl Optic<'_> {
    fn raster(&self, bounds: Rectangle) -> image::Handle {
        let lens = matches!(self.shape, Shape::Lens { .. });
        let (scale, edge_radius, strength, tint, absorption): (f32, f32, f32, Color, f32) =
            match self.shape {
                Shape::Hero => (1.0, 23.0, 15.0, self.colors.art, 0.46),
                Shape::Rail => (0.95, 21.0, 9.0, self.colors.rail, 0.60),
                Shape::Lens { stretch, .. } => (
                    1.65,
                    16.0 + stretch.abs() * 0.22,
                    11.0,
                    self.colors.hover,
                    0.39,
                ),
            };
        let width = (bounds.width * scale).ceil().clamp(2.0, 750.0) as u32;
        let height = (bounds.height * scale).ceil().clamp(2.0, 660.0) as u32;
        let hx = bounds.width * 0.5;
        let hy = bounds.height * 0.5 - 2.0;
        let radius = edge_radius.min(hy);
        let sample = self.aurora.sampler(self.window);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        let cold = self.colors.glint_cool();
        let warm = self.colors.glint_warm();
        let tint = [tint.r, tint.g, tint.b];
        for row in 0..height {
            let y = (row as f32 + 0.5) * bounds.height / height as f32;
            for col in 0..width {
                let x = (col as f32 + 0.5) * bounds.width / width as f32;
                let dx = x - hx;
                let dy = y - hy - 0.5;
                let qx = dx.abs() - (hx - radius - 1.0);
                let qy = dy.abs() - (hy - radius);
                let outer = qx.max(0.0).hypot(qy.max(0.0));
                let distance = outer + qx.max(qy).min(0.0) - radius;
                let alpha = (0.75 - distance).clamp(0.0, 1.0);
                if alpha == 0.0 {
                    let contact = (1.0 - distance / 4.0).clamp(0.0, 1.0)
                        * (0.5 + dy / (2.0 * hy)).clamp(0.0, 1.0);
                    pixels.extend([8, 14, 38, byte(contact * 0.26)]);
                    continue;
                }
                let (nx, ny) = if outer > 0.001 {
                    (
                        dx.signum() * qx.max(0.0) / outer,
                        dy.signum() * qy.max(0.0) / outer,
                    )
                } else if qx > qy {
                    (dx.signum(), 0.0)
                } else {
                    (0.0, dy.signum())
                };
                let depth = -distance.max(-100.0);
                let bevel = (1.0 - depth / if lens { 9.0 } else { 11.0 }).clamp(0.0, 1.0);
                let wall = bevel * bevel * strength;
                let focus_x = if lens { 0.90 } else { 0.975 };
                let focus_y = if lens { 0.76 } else { 0.96 };
                let u = bounds.x + hx + dx * focus_x - nx * wall;
                let v = bounds.y + hy + 0.5 + dy * focus_y - ny * wall;
                let center = sample(u, v);
                let fringe = if bevel > 0.12 {
                    sample(u + nx * bevel * 3.0, v + ny * bevel * 3.0)
                } else {
                    center
                };
                let facing = (-nx * 0.54 - ny * 0.83).clamp(0.0, 1.0);
                let opposing = (nx * 0.45 + ny * 0.85).clamp(0.0, 1.0);
                let across = x / bounds.width;
                let upper_arc = (1.0 - (across - 0.23).abs() * 1.35).clamp(0.0, 1.0);
                let lower_arc = (1.0 - (across - 0.80).abs() * 1.8).clamp(0.0, 1.0);
                let lip = (1.0 - (depth - 1.05).abs() / 2.0).clamp(0.0, 1.0);
                let split = (1.0 - (depth - 4.5).abs() / 3.1).clamp(0.0, 1.0);
                let pool = if lens {
                    let x = (across - 0.28) / 0.65;
                    let y = (y / bounds.height - 0.39) / 0.56;
                    (1.0 - x * x - y * y).max(0.0) * 0.10
                } else {
                    0.0
                };
                let sheen = lip * (0.22 + facing * upper_arc * 0.60) + bevel * facing * 0.15 + pool;
                let reflected = lip * opposing * lower_arc * 0.55 + split * opposing * 0.24;
                let underside = ((dy / hy + 0.12).clamp(0.0, 1.0)) * bevel * 0.25;
                for channel in 0..3 {
                    let incoming = if channel == 0 {
                        fringe[channel]
                    } else {
                        center[channel]
                    };
                    let absorbed = incoming * (1.0 - absorption) + tint[channel] * absorption;
                    let value = mix(
                        mix(
                            absorbed * (1.0 - underside),
                            component(cold, channel),
                            sheen,
                        ),
                        component(warm, channel),
                        reflected,
                    );
                    pixels.push(byte(value));
                }
                pixels.push(byte(alpha * if lens { 0.97 } else { 0.92 }));
            }
        }
        image::Handle::from_rgba(width, height, pixels)
    }
}

fn mix(a: f32, b: f32, weight: f32) -> f32 {
    a + (b - a) * weight
}
fn byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}
fn component(c: Color, channel: usize) -> f32 {
    [c.r, c.g, c.b][channel]
}

// Only the row content is transformed. The surrounding iced button retains its
// original layout, pointer hit region, focus and event handling.
struct Magnified<'a> {
    body: View<'a>,
    scale: f32,
}

pub fn magnified(body: View<'_>, amount: f32) -> View<'_> {
    if amount < 0.005 {
        body
    } else {
        View::new(Magnified {
            body,
            scale: 1.0 + amount * 0.082,
        })
    }
}

impl Widget<Message, Theme, Renderer> for Magnified<'_> {
    fn size(&self) -> Size<Length> {
        self.body.as_widget().size()
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.body)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.body]);
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.body
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let anchor_x = bounds.x + 4.0;
        let anchor_y = bounds.center_y();
        let scale = self.scale;
        let zoom = Transformation::translate(anchor_x * (1.0 - scale), anchor_y * (1.0 - scale))
            * Transformation::scale(scale);
        renderer.with_transformation(zoom, |renderer| {
            self.body.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        });
    }
}
