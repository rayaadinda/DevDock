use anyhow::Context as _;
use devdock_core::{RenderedPill, ServiceHealth};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_METRICS,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HDC, HGDIOBJ,
    SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::w;

/// Physical pixel bounds of a rendered pill within the taskbar strip window.
#[derive(Debug, Clone)]
pub struct PillHitBox {
    pub id: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PillHitBox {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

struct MeasuredPill<'a> {
    pill: &'a RenderedPill,
    utf16: Vec<u16>,
    width_px: i32,
    text_width_px: f32,
    text_height_px: f32,
}

/// Direct2D + DirectWrite per-pixel-alpha renderer for the live Windows 11 taskbar strip.
pub struct StripRenderer {
    _d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: ID2D1DCRenderTarget,
    text_format: IDWriteTextFormat,
    last_dpi: u32,
}

impl StripRenderer {
    pub fn new(initial_dpi: u32) -> anyhow::Result<Self> {
        let dpi = initial_dpi.max(96);
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .context("D2D1CreateFactory failed")?;

        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .context("DWriteCreateFactory failed")?;

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };

        let render_target = unsafe { d2d_factory.CreateDCRenderTarget(&props) }
            .context("CreateDCRenderTarget failed")?;

        let text_format = create_text_format(&dwrite_factory, dpi)?;

        Ok(Self {
            _d2d_factory: d2d_factory,
            dwrite_factory,
            render_target,
            text_format,
            last_dpi: dpi,
        })
    }

    pub fn ensure_dpi(&mut self, dpi: u32) -> anyhow::Result<()> {
        let dpi = dpi.max(96);
        if dpi != self.last_dpi {
            self.text_format = create_text_format(&self.dwrite_factory, dpi)?;
            self.last_dpi = dpi;
        }
        Ok(())
    }

    /// Measures all pills and returns `(strip_width_px, strip_height_px, hit_boxes)`.
    pub fn measure_strip(
        &self,
        pills: &[RenderedPill],
        dpi: u32,
    ) -> anyhow::Result<(i32, i32, Vec<PillHitBox>)> {
        let scale = dpi.max(96) as f32 / 96.0;
        let strip_height = (34.0 * scale).round() as i32;
        let pill_pad_y = (3.0 * scale).round() as i32;
        let pill_gap = (4.0 * scale).round() as i32;
        let outer_pad = (4.0 * scale).round() as i32;

        let measured = self.measure_pills(pills, scale)?;
        let mut cursor_x = outer_pad;
        let mut boxes = Vec::with_capacity(measured.len());

        for (ix, item) in measured.iter().enumerate() {
            if ix > 0 {
                cursor_x += pill_gap;
            }
            boxes.push(PillHitBox {
                id: item.pill.id.clone(),
                left: cursor_x,
                top: pill_pad_y,
                right: cursor_x + item.width_px,
                bottom: strip_height - pill_pad_y,
            });
            cursor_x += item.width_px;
        }

        let total_width = (cursor_x + outer_pad).max(16);
        Ok((total_width, strip_height, boxes))
    }

    /// Renders `pills` into a premultiplied BGRA DIB and commits it via `UpdateLayeredWindow`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_and_present(
        &mut self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        dpi: u32,
        light_taskbar: bool,
        hovered_id: Option<&str>,
        pills: &[RenderedPill],
    ) -> anyhow::Result<(i32, i32, Vec<PillHitBox>)> {
        self.ensure_dpi(dpi)?;
        let scale = dpi.max(96) as f32 / 96.0;
        let strip_height = (34.0 * scale).round() as i32;
        let pill_pad_y = (3.0 * scale).round() as i32;
        let pill_pad_x = (8.0 * scale).round();
        let pill_gap = (4.0 * scale).round() as i32;
        let outer_pad = (4.0 * scale).round() as i32;
        let dot_radius = 3.1 * scale;
        let dot_text_gap = 6.0 * scale;

        let measured = self.measure_pills(pills, scale)?;
        let mut cursor_x = outer_pad;
        let mut boxes = Vec::with_capacity(measured.len());

        for (ix, item) in measured.iter().enumerate() {
            if ix > 0 {
                cursor_x += pill_gap;
            }
            boxes.push(PillHitBox {
                id: item.pill.id.clone(),
                left: cursor_x,
                top: pill_pad_y,
                right: cursor_x + item.width_px,
                bottom: strip_height - pill_pad_y,
            });
            cursor_x += item.width_px;
        }
        let width_px = (cursor_x + outer_pad).max(16);

        let hdc_mem = unsafe { CreateCompatibleDC(None) };
        if hdc_mem.is_invalid() {
            anyhow::bail!("CreateCompatibleDC failed");
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width_px,
                biHeight: -strip_height, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbitmap =
            unsafe { CreateDIBSection(Some(hdc_mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
                .context("CreateDIBSection failed")?;
        let old_obj: HGDIOBJ = unsafe { SelectObject(hdc_mem, hbitmap.into()) };

        let result = (|| -> anyhow::Result<()> {
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: width_px,
                bottom: strip_height,
            };
            unsafe {
                self.render_target.BindDC(hdc_mem, &bind_rect)?;
                self.render_target.BeginDraw();
                self.render_target
                    .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                self.render_target
                    .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                self.render_target.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));

                let hover_color = if light_taskbar {
                    D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.06,
                    }
                } else {
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.09,
                    }
                };
                let hover_brush = self
                    .render_target
                    .CreateSolidColorBrush(&hover_color, None)?;

                for (item, hit) in measured.iter().zip(boxes.iter()) {
                    let is_hovered = hovered_id == Some(item.pill.id.as_str());
                    if is_hovered {
                        let rrect = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: hit.left as f32,
                                top: hit.top as f32,
                                right: hit.right as f32,
                                bottom: hit.bottom as f32,
                            },
                            radiusX: 5.0 * scale,
                            radiusY: 5.0 * scale,
                        };
                        self.render_target
                            .FillRoundedRectangle(&rrect, &hover_brush);
                    }

                    let dot_color = status_dot_color(item.pill.health, light_taskbar);
                    let dot_brush = self.render_target.CreateSolidColorBrush(&dot_color, None)?;
                    let center_y = (hit.top + hit.bottom) as f32 * 0.5;
                    let dot_cx = hit.left as f32 + pill_pad_x + dot_radius;
                    let dot_rect = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: dot_cx - dot_radius,
                            top: center_y - dot_radius,
                            right: dot_cx + dot_radius,
                            bottom: center_y + dot_radius,
                        },
                        radiusX: dot_radius,
                        radiusY: dot_radius,
                    };
                    self.render_target
                        .FillRoundedRectangle(&dot_rect, &dot_brush);

                    let text_alpha = if item.pill.health == ServiceHealth::Stopped {
                        0.48
                    } else {
                        0.96
                    };
                    let fg = if light_taskbar {
                        D2D1_COLOR_F {
                            r: 0.11,
                            g: 0.12,
                            b: 0.14,
                            a: text_alpha,
                        }
                    } else {
                        D2D1_COLOR_F {
                            r: 0.96,
                            g: 0.97,
                            b: 0.98,
                            a: text_alpha,
                        }
                    };
                    let text_brush = self.render_target.CreateSolidColorBrush(&fg, None)?;

                    let text_left = dot_cx + dot_radius + dot_text_gap;
                    let text_top = center_y - item.text_height_px * 0.5 - (0.5 * scale);
                    let text_rect = D2D_RECT_F {
                        left: text_left,
                        top: text_top,
                        right: text_left + item.text_width_px + 4.0 * scale,
                        bottom: text_top + item.text_height_px + 2.0 * scale,
                    };

                    self.render_target.DrawText(
                        &item.utf16,
                        &self.text_format,
                        &text_rect,
                        &text_brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                self.render_target.EndDraw(None, None)?;

                let pt_dst = POINT {
                    x: screen_x,
                    y: screen_y,
                };
                let pt_src = POINT { x: 0, y: 0 };
                let size = SIZE {
                    cx: width_px,
                    cy: strip_height,
                };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };

                UpdateLayeredWindow(
                    hwnd,
                    None,
                    Some(&pt_dst),
                    Some(&size),
                    Some(HDC(hdc_mem.0)),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )?;
            }
            Ok(())
        })();

        unsafe {
            let _ = SelectObject(hdc_mem, old_obj);
            let _ = DeleteObject(hbitmap.into());
            let _ = DeleteDC(hdc_mem);
        }

        result.map(|_| (width_px, strip_height, boxes))
    }

    fn measure_pills<'a>(
        &self,
        pills: &'a [RenderedPill],
        scale: f32,
    ) -> anyhow::Result<Vec<MeasuredPill<'a>>> {
        let pill_pad_x = 8.0 * scale;
        let dot_diameter = 6.2 * scale;
        let dot_text_gap = 6.0 * scale;

        let mut measured = Vec::with_capacity(pills.len());
        for pill in pills {
            let utf16: Vec<u16> = pill.text.encode_utf16().collect();
            let layout = unsafe {
                self.dwrite_factory.CreateTextLayout(
                    &utf16,
                    &self.text_format,
                    500.0 * scale,
                    40.0 * scale,
                )
            }?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe {
                layout.GetMetrics(&mut metrics)?;
            }
            let total_w = (pill_pad_x * 2.0
                + dot_diameter
                + dot_text_gap
                + metrics.widthIncludingTrailingWhitespace)
                .ceil() as i32;
            measured.push(MeasuredPill {
                pill,
                utf16,
                width_px: total_w,
                text_width_px: metrics.widthIncludingTrailingWhitespace,
                text_height_px: metrics.height,
            });
        }
        Ok(measured)
    }
}

fn create_text_format(dwrite: &IDWriteFactory, dpi: u32) -> anyhow::Result<IDWriteTextFormat> {
    let scale = dpi.max(96) as f32 / 96.0;
    let font_size = 12.0 * scale;
    let fmt = unsafe {
        dwrite.CreateTextFormat(
            w!("Segoe UI Variable Text"),
            None,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            font_size,
            w!("en-us"),
        )
    }
    .or_else(|_| unsafe {
        dwrite.CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            font_size,
            w!("en-us"),
        )
    })
    .context("CreateTextFormat failed")?;
    Ok(fmt)
}

fn status_dot_color(health: ServiceHealth, light_taskbar: bool) -> D2D1_COLOR_F {
    match (health, light_taskbar) {
        (ServiceHealth::Up | ServiceHealth::External, false) => D2D1_COLOR_F {
            r: 0.29,
            g: 0.87,
            b: 0.50,
            a: 0.95,
        },
        (ServiceHealth::Up | ServiceHealth::External, true) => D2D1_COLOR_F {
            r: 0.09,
            g: 0.64,
            b: 0.29,
            a: 0.95,
        },
        (ServiceHealth::Starting | ServiceHealth::Unhealthy, false) => D2D1_COLOR_F {
            r: 0.98,
            g: 0.75,
            b: 0.14,
            a: 0.95,
        },
        (ServiceHealth::Starting | ServiceHealth::Unhealthy, true) => D2D1_COLOR_F {
            r: 0.85,
            g: 0.47,
            b: 0.02,
            a: 0.95,
        },
        (ServiceHealth::Crashed, false) => D2D1_COLOR_F {
            r: 0.97,
            g: 0.44,
            b: 0.44,
            a: 0.98,
        },
        (ServiceHealth::Crashed, true) => D2D1_COLOR_F {
            r: 0.86,
            g: 0.15,
            b: 0.15,
            a: 0.98,
        },
        (ServiceHealth::Stopped, false) => D2D1_COLOR_F {
            r: 0.58,
            g: 0.64,
            b: 0.72,
            a: 0.45,
        },
        (ServiceHealth::Stopped, true) => D2D1_COLOR_F {
            r: 0.39,
            g: 0.45,
            b: 0.55,
            a: 0.50,
        },
    }
}
