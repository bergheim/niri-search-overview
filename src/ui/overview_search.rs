use std::cell::RefCell;
use std::f64::consts::FRAC_PI_2;

use ordered_float::NotNan;
use pangocairo::cairo::{self, ImageSurface};
use pangocairo::pango::{Alignment, FontDescription};
use smithay::backend::renderer::element::Kind;
use smithay::output::Output;
use smithay::reexports::gbm::Format as Fourcc;
use smithay::utils::{Point, Transform};

use crate::render_helpers::memory::MemoryBuffer;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::utils::{output_size, to_physical_precise_round};

const PADDING: i32 = 20;
const FONT: &str = "sans 18px";
const RADIUS: f64 = 14.;
const BORDER: i32 = 4;
// Distance of the bar from the top of the output.
const MARGIN: f64 = 64.;

/// On-screen search bar shown while filtering the overview.
pub struct OverviewSearchUi {
    /// Cached rendered buffer keyed by (scale, query) so we only re-rasterize on change.
    cache: RefCell<Option<(NotNan<f64>, String, MemoryBuffer)>>,
}

impl OverviewSearchUi {
    pub fn new() -> Self {
        Self {
            cache: RefCell::new(None),
        }
    }

    pub fn render<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        output: &Output,
        query: &str,
    ) -> Option<PrimaryGpuTextureRenderElement> {
        let _span = tracy_client::span!("OverviewSearchUi::render");

        let scale = output.current_scale().fractional_scale();
        let output_size = output_size(output);

        let mut cache = self.cache.borrow_mut();
        let stale = match &*cache {
            Some((s, q, _)) => s.into_inner() != scale || q != query,
            None => true,
        };
        if stale {
            match render(query, scale) {
                Ok(buffer) => {
                    *cache = Some((NotNan::new(scale).unwrap(), query.to_owned(), buffer));
                }
                Err(err) => {
                    warn!("error rendering overview search bar: {err:?}");
                    return None;
                }
            }
        }

        let (_, _, buffer) = cache.as_ref().unwrap();
        let size = buffer.logical_size();
        let Ok(buffer) = TextureBuffer::from_memory_buffer(renderer.as_gles_renderer(), buffer)
        else {
            return None;
        };

        // Centered horizontally, near the top.
        let location = Point::from(((output_size.w - size.w) / 2., MARGIN));
        let mut location = location.to_physical_precise_round(scale).to_logical(scale);
        location.x = f64::max(0., location.x);
        location.y = f64::max(0., location.y);

        let elem = TextureRenderElement::from_texture_buffer(
            buffer,
            location,
            1.,
            None,
            None,
            Kind::Unspecified,
        );

        Some(PrimaryGpuTextureRenderElement(elem))
    }
}

impl Default for OverviewSearchUi {
    fn default() -> Self {
        Self::new()
    }
}

fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.).min(h / 2.);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.);
    cr.arc(x + w - r, y + h - r, r, 0., FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, 2. * FRAC_PI_2);
    cr.arc(x + r, y + r, r, 2. * FRAC_PI_2, 3. * FRAC_PI_2);
    cr.close_path();
}

fn render(query: &str, scale: f64) -> anyhow::Result<MemoryBuffer> {
    let _span = tracy_client::span!("overview_search::render");

    let markup = if query.is_empty() {
        String::from("<span foreground='#9399b2'>Type to filter windows…</span>")
    } else {
        format!(
            "<span foreground='#89b4fa'>🔍 </span>\
             <span foreground='#cdd6f4'>{}</span>\
             <span foreground='#f5c2e7'>▏</span>",
            escape_markup(query)
        )
    };

    let padding: i32 = to_physical_precise_round(scale, PADDING);

    let mut font = FontDescription::from_string(FONT);
    font.set_absolute_size(to_physical_precise_round(scale, font.size()));

    // Measure.
    let surface = ImageSurface::create(cairo::Format::ARgb32, 0, 0)?;
    let cr = cairo::Context::new(&surface)?;
    let layout = pangocairo::functions::create_layout(&cr);
    layout.context().set_round_glyph_positions(false);
    layout.set_font_description(Some(&font));
    layout.set_alignment(Alignment::Left);
    layout.set_markup(&markup);

    let (text_width, text_height) = layout.pixel_size();
    // Keep a minimum width so the bar looks stable as the query grows/shrinks.
    let min_width: i32 = to_physical_precise_round(scale, 420.);
    let width = text_width.max(min_width) + padding * 2;
    let height = text_height + padding * 2;

    let surface = ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    let cr = cairo::Context::new(&surface)?;

    let radius = RADIUS * scale;
    let border = (f64::from(BORDER) / 2. * scale).round() * 2.;
    let inset = border / 2.;

    // Background.
    rounded_rect(
        &cr,
        inset,
        inset,
        f64::from(width) - border,
        f64::from(height) - border,
        radius,
    );
    cr.set_source_rgba(0.118, 0.118, 0.18, 0.94);
    cr.fill_preserve()?;
    // Accent border.
    cr.set_source_rgba(0.537, 0.706, 0.98, 0.85);
    cr.set_line_width(border);
    cr.stroke()?;

    // Text, vertically centered.
    cr.move_to(padding.into(), padding.into());
    let layout = pangocairo::functions::create_layout(&cr);
    layout.context().set_round_glyph_positions(false);
    layout.set_font_description(Some(&font));
    layout.set_alignment(Alignment::Left);
    layout.set_markup(&markup);
    cr.set_source_rgb(1., 1., 1.);
    pangocairo::functions::show_layout(&cr, &layout);
    drop(cr);

    let data = surface.take_data().unwrap();
    let buffer = MemoryBuffer::new(
        data.to_vec(),
        Fourcc::Argb8888,
        (width, height),
        scale,
        Transform::Normal,
    );

    Ok(buffer)
}
