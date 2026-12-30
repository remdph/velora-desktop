//! The translucent material of the Windows 11 taskbar.
//!
//! DWM offers applications a ready-made acrylic, but it is a different, much clearer one. The taskbar uses
//! the "acrylic base" recipe from Windows' own design system: whatever is behind the window, blurred, with
//! its brightness pulled towards a tint and then partly coloured by it. This builds that recipe.

use crate::gfx::{Canvas, rect};
use crate::log;
use crate::shadow::Shadow;
use crate::theme::{Color, MaterialKind, MaterialStyle, Theme, WindowMaterial};
use crate::win::is_windows_11;
use std::cell::{Cell, OnceCell, RefCell};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
};
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionClip, CompositionEffectSourceParameter, Compositor, SpriteVisual};
use windows::Win32::Foundation::{E_BOUNDS, E_NOTIMPL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_BLEND_MODE, D2D1_BLEND_MODE_COLOR, D2D1_BLEND_MODE_LUMINOSITY};
use windows::Win32::Graphics::Direct2D::{CLSID_D2D1Blend, CLSID_D2D1Flood};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, GWL_STYLE, GetWindowLongPtrW, WINDOW_STYLE, WM_NCACTIVATE, WS_THICKFRAME};
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, Result, h, implement, s, w};
use windows_numerics::Vector2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Edge to edge, like a bar.
    Flat,
    /// Rounded corners with border and shadow, like a flyout. The radius is in device-independent pixels.
    Floating(f32),
    /// The same corners with nothing around them, for something that changes size all the time.
    Bare(f32),
}

/// What the window still has to paint itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Applied {
    /// Opaque background, when there is no translucent one.
    pub background: Option<Color>,
    /// Radius in pixels, when Windows has no matching corner of its own. The window then paints its
    /// background and border in that shape.
    pub radius: Option<f32>,
    /// Width in pixels, and colour. See-through, over what is behind the window and not over the material.
    border: (f32, Color),
}

impl Applied {
    /// Paints it, under everything else the window draws.
    pub fn draw(&self, c: &Canvas, w: f32, h: f32) {
        let whole = rect(0.0, 0.0, w, h);
        let Some(radius) = self.radius else {
            if let Some(background) = self.background {
                c.fill(whole, background);
            }
            return;
        };
        let radius = radius.min(w / 2.0).min(h / 2.0);
        let (line, color) = self.border;
        if let Some(background) = self.background {
            c.fill_round(rect(line, line, w - 2.0 * line, h - 2.0 * line), (radius - line).max(0.0), background);
        }
        if line > 0.0 {
            c.stroke_round(whole, radius, line, color);
        }
    }
}

/// The border Windows 11 gives to floating windows.
fn edge(dark: bool) -> Color {
    if dark { Color::rgb(0x53, 0x53, 0x53).alpha(0.557) } else { Color::rgb(0, 0, 0).alpha(0.23) }
}

enum Kind {
    Color(Color),
    /// Combines two sources, the lower one first.
    Blend(u32),
}

/// The inputs of an effect. Windows tells nodes apart by address, so they are created once and kept.
struct Sources(Vec<IGraphicsEffectSource>);

// SAFETY: only holds `Effect`, which is immutable, and `CompositionEffectSourceParameter`, which is agile.
unsafe impl Send for Sources {}
unsafe impl Sync for Sources {}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    kind: Kind,
    sources: Sources,
}

impl Effect {
    fn color(color: Color) -> IGraphicsEffect {
        Self { kind: Kind::Color(color), sources: Sources(Vec::new()) }.into()
    }

    fn blend(mode: D2D1_BLEND_MODE, below: IGraphicsEffectSource, above: Color) -> Result<IGraphicsEffect> {
        let sources = Sources(vec![below, Self::color(above).cast()?]);
        Ok(Self { kind: Kind::Blend(mode.0 as u32), sources }.into())
    }
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(match self.kind {
            Kind::Color(_) => CLSID_D2D1Flood,
            Kind::Blend(_) => CLSID_D2D1Blend,
        })
    }
    fn GetNamedPropertyMapping(
        &self,
        _: &PCWSTR,
        _: *mut u32,
        _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        Err(E_NOTIMPL.into()) // Only needed to animate properties.
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetProperty(&self, _: u32) -> Result<IPropertyValue> {
        match self.kind {
            Kind::Color(c) => PropertyValue::CreateSingleArray(&[c.r, c.g, c.b, c.a])?.cast(),
            Kind::Blend(mode) => PropertyValue::CreateUInt32(mode)?.cast(),
        }
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources.0.get(index as usize).cloned().ok_or_else(|| E_BOUNDS.into())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.0.len() as u32)
    }
}

/// The whole material, reading what is behind the window from a source called "backdrop".
fn effect(style: &MaterialStyle) -> Result<IGraphicsEffect> {
    let tint = style.tint;
    let backdrop = CompositionEffectSourceParameter::Create(h!("backdrop"))?.cast()?;
    // Not a mistake: Direct2D has the names of these two modes swapped. "Color" takes the brightness of the
    // upper layer and "luminosity" its hue.
    let dimmed = Effect::blend(D2D1_BLEND_MODE_COLOR, backdrop, tint.alpha(style.luminosity / 100.0))?;
    Effect::blend(D2D1_BLEND_MODE_LUMINOSITY, dimmed.cast()?, tint.alpha(style.tint_opacity / 100.0))
}

thread_local! {
    /// The compositor needs a dispatcher queue on its thread, alive for as long as it is.
    static COMPOSITOR: OnceCell<Option<(DispatcherQueueController, Compositor)>> = const { OnceCell::new() };
}

fn compositor() -> Option<Compositor> {
    let create = || -> Result<_> {
        let options = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE, // The thread already chose its apartment.
        };
        Ok((unsafe { CreateDispatcherQueueController(options)? }, Compositor::new()?))
    };
    COMPOSITOR.with(|cell| {
        cell.get_or_init(|| create().inspect_err(|e| log!("compositor: {e}")).ok()).as_ref().map(|(_, c)| c.clone())
    })
}

/// The material behind one window. It sits below everything the window draws.
///
/// The window has to answer `WM_NCACTIVATE` through [`stay_active`].
pub struct Material {
    hwnd: HWND,
    layer: Option<(DesktopWindowTarget, SpriteVisual)>,
    /// Corner radius and border in pixels, while this clips the material itself.
    shape: Cell<Option<(f32, f32)>>,
    shadow: RefCell<Option<Shadow>>,
}

impl Material {
    pub fn new(hwnd: HWND) -> Self {
        let whole = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &whole) };
        let create = |compositor: Compositor| -> Result<_> {
            let interop: ICompositorDesktopInterop = compositor.cast()?;
            let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
            target.SetRoot(&visual)?;
            Ok((target, visual))
        };
        let allowed = if is_windows_11() { attribute_i32(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, 1) } else { older_backdrop(hwnd) };
        let layer = compositor()
            .filter(|_| allowed)
            .and_then(|c| create(c).inspect_err(|e| log!("material: {e}")).ok());
        Self { hwnd, layer, shape: Cell::default(), shadow: RefCell::default() }
    }

    /// Follows a theme. `scale` is that of the monitor.
    pub fn apply(&self, theme: &Theme, style: &MaterialStyle, shape: Shape, scale: f32) -> Applied {
        attribute_i32(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, theme.dark as i32);
        // Windows only rounds by 8 or 4; it adds a border and a shadow when it does.
        let (corner, own) = match shape {
            Shape::Flat => (DWMWCP_DONOTROUND, None),
            Shape::Bare(radius) => (DWMWCP_DONOTROUND, Some(radius * scale)),
            // Windows 10 does not round at all.
            Shape::Floating(radius) if !is_windows_11() => (DWMWCP_DONOTROUND, Some(radius * scale)),
            Shape::Floating(8.0) => (DWMWCP_ROUND, None),
            Shape::Floating(4.0) => (DWMWCP_ROUNDSMALL, None),
            Shape::Floating(radius) => (DWMWCP_DONOTROUND, Some(radius * scale)),
        };
        attribute_i32(self.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, corner.0);
        let border = if corner == DWMWCP_DONOTROUND { DWMWA_COLOR_NONE } else { DWMWA_COLOR_DEFAULT };
        attribute_i32(self.hwnd, DWMWA_BORDER_COLOR, border as i32);
        stay_active(self.hwnd, LPARAM(0));
        let bare = matches!(shape, Shape::Bare(_));
        let line = if bare { 0.0 } else { (theme.shape.line * scale).round() };
        self.shape.set(own.map(|radius| (radius, line)));
        self.cast(own.filter(|_| !bare), scale, theme.dark);

        let clear = Applied { background: None, radius: own, border: (line, edge(theme.dark)) };
        let opaque = Applied { background: Some(style.tint.alpha(1.0)), ..clear };
        let Some((_, visual)) = &self.layer else { return opaque };
        if style.kind == MaterialKind::Solid || !theme.transparency {
            let _ = visual.SetBrush(None);
            return opaque;
        }
        let paint = || -> Result<()> {
            let compositor = visual.Compositor()?;
            if style.kind == MaterialKind::Transparent {
                let byte = |v: f32| (v * 255.0).round() as u8;
                let c = style.tint;
                let color = windows::UI::Color {
                    A: byte(style.tint_opacity / 100.0),
                    R: byte(c.r),
                    G: byte(c.g),
                    B: byte(c.b),
                };
                return visual.SetBrush(&compositor.CreateColorBrushWithColor(color)?);
            }
            let brush = compositor.CreateEffectFactory(&effect(style)?)?.CreateBrush()?;
            brush.SetSourceParameter(h!("backdrop"), &compositor.CreateHostBackdropBrush()?)?;
            visual.SetBrush(&brush)
        };
        match paint() {
            Ok(()) => clear,
            Err(e) => {
                log!("material brush: {e}");
                opaque
            }
        }
    }

    /// Windows only gives a shadow to the corners it rounds, and to windows that can be resized.
    fn cast(&self, radius: Option<f32>, scale: f32, dark: bool) {
        let framed = WINDOW_STYLE(unsafe { GetWindowLongPtrW(self.hwnd, GWL_STYLE) } as u32).contains(WS_THICKFRAME);
        let radius = radius.filter(|_| !framed);
        if self.shadow.borrow().as_ref().map(|s| radius.is_some_and(|r| s.is_like(r, scale, dark))).unwrap_or(radius.is_none()) {
            return;
        }
        // The old one goes first: both watch the window under the same name.
        self.shadow.take();
        self.shadow.replace(radius.and_then(|r| Shadow::new(self.hwnd, r, scale, dark)));
    }

    /// Adapts the rounded shape to the size of the window, in pixels.
    pub fn resize(&self, width: f32, height: f32) {
        let Some((_, visual)) = &self.layer else { return };
        let clip = || -> Result<()> {
            let Some((radius, line)) = self.shape.get() else { return visual.SetClip(None) };
            visual.SetClip(&rounded(&visual.Compositor()?, width, height, radius.min(width / 2.0).min(height / 2.0), line)?)
        };
        if let Err(e) = clip() {
            log!("material shape: {e}");
        }
    }
}

/// The shape inside the border.
fn rounded(compositor: &Compositor, width: f32, height: f32, radius: f32, line: f32) -> Result<CompositionClip> {
    let radius = (radius - line).max(0.0);
    let corner = Vector2 { x: radius, y: radius };
    if !is_windows_11() {
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        shape.SetOffset(Vector2 { x: line, y: line })?;
        shape.SetSize(Vector2 { x: width - 2.0 * line, y: height - 2.0 * line })?;
        shape.SetCornerRadius(corner)?;
        return compositor.CreateGeometricClipWithGeometry(&shape)?.cast();
    }
    let clip = compositor.CreateRectangleClip()?;
    clip.SetLeft(line)?;
    clip.SetTop(line)?;
    clip.SetRight(width - line)?;
    clip.SetBottom(height - line)?;
    clip.SetTopLeftRadius(corner)?;
    clip.SetTopRightRadius(corner)?;
    clip.SetBottomLeftRadius(corner)?;
    clip.SetBottomRightRadius(corner)?;
    clip.cast()
}

/// Lets a window see what is behind it on Windows 10, where only an undocumented function does.
fn older_backdrop(hwnd: HWND) -> bool {
    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Attribute {
        kind: u32,
        data: *mut Accent,
        size: usize,
    }
    const ACCENT_POLICY: u32 = 19;
    const HOST_BACKDROP: u32 = 5;
    let mut accent = Accent { state: HOST_BACKDROP, flags: 0, color: 0, animation: 0 };
    let mut attribute = Attribute { kind: ACCENT_POLICY, data: &mut accent, size: size_of::<Accent>() };
    unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll")).ok();
        let Some(call) = user32.and_then(|m| GetProcAddress(m, s!("SetWindowCompositionAttribute"))) else { return false };
        let call: unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL = std::mem::transmute(call);
        call(hwnd, &mut attribute).as_bool()
    }
}

/// The material of application windows. Returns whether it is translucent.
pub fn window(hwnd: HWND, theme: &Theme) -> bool {
    dress_window(hwnd, theme, MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 })
}

/// The same for a window that draws its own caption buttons, with [`crate::frame::Buttons::as_tall_as`]: those of
/// Windows are part of the frame, so it does not go into the window.
pub fn window_without_buttons(hwnd: HWND, theme: &Theme) -> bool {
    dress_window(hwnd, theme, MARGINS::default())
}

/// The same for a window with a [`Material`]: it is over the buttons of Windows, but they are seen through one that is
/// transparent.
pub fn leave_out_buttons(hwnd: HWND) {
    let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default()) };
}

fn dress_window(hwnd: HWND, theme: &Theme, frame: MARGINS) -> bool {
    attribute_i32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, theme.dark as i32);
    let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &frame) };
    let kind = match theme.window.material {
        WindowMaterial::MicaAlt => DWMSBT_TABBEDWINDOW,
        WindowMaterial::Mica => DWMSBT_MAINWINDOW,
        WindowMaterial::Acrylic => DWMSBT_TRANSIENTWINDOW,
        WindowMaterial::Solid => DWMSBT_NONE,
    };
    is_windows_11() && attribute_i32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, kind.0) && theme.transparency && kind != DWMSBT_NONE
}

fn attribute_i32(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: i32) -> bool {
    unsafe { DwmSetWindowAttribute(hwnd, attribute, (&raw const value).cast(), 4) }.is_ok()
}

/// Draws the frame as active, because Windows changes the look of inactive windows and shell surfaces never
/// activate.
pub fn stay_active(hwnd: HWND, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, WM_NCACTIVATE, WPARAM(1), l) }
}
