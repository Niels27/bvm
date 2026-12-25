//! Blurs what is behind the panel, with an adjustable strength. DWM's own backdrops have one fixed look,
//! so this uses Windows.UI.Composition. Its visuals always cover the content of their own window, so the blur
//! gets a window to itself, kept right behind the panel.

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionEffectBrush, CompositionEffectSourceParameter, Compositor, SpriteVisual};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_HOSTBACKDROPBRUSH, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, h, implement, w};
use std::sync::atomic::{AtomicBool, Ordering};

/// Extra blur radius (standard deviation) at full strength, in pixels.
const MAX_RADIUS: f32 = 40.0;

/// Whether the blur's window should show while the panel does.
static ON: AtomicBool = AtomicBool::new(false);

pub struct Blur {
    panel: HWND,
    pub hwnd: HWND,
    brush: CompositionEffectBrush,
    visual: SpriteVisual,
    // Composition stops when these are dropped.
    _target: DesktopWindowTarget,
    _queue: Option<DispatcherQueueController>,
}

impl Blur {
    /// Call on the panel's own thread, which must run a message loop. Needs Windows 11.
    pub fn new(panel: HWND) -> Result<Self> {
        let options = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        // Fails when the thread already has a queue, which serves just as well.
        let queue = unsafe { CreateDispatcherQueueController(options) }.ok();
        let style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = unsafe { CreateWindowExW(style, w!("STATIC"), w!(""), WS_POPUP | WS_DISABLED, 0, 0, 1, 1, None, None, None, None) }?;
        let made = Self::fill(panel, hwnd, queue);
        if made.is_err() {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        made
    }

    fn fill(panel: HWND, hwnd: HWND, queue: Option<DispatcherQueueController>) -> Result<Self> {
        set_attribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, 1)?;
        set_attribute(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE)?;
        set_attribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1)?;
        let compositor = Compositor::new()?;
        let target = unsafe { compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false) }?;
        let effect: IGraphicsEffect = GaussianBlur { source: CompositionEffectSourceParameter::Create(h!("backdrop"))? }.into();
        let animated = windows_collections::IIterable::from(vec![h!("Blur.Radius").clone()]);
        let brush = compositor.CreateEffectFactoryWithProperties(&effect, &animated)?.CreateBrush()?;
        brush.SetSourceParameter(h!("backdrop"), &compositor.CreateHostBackdropBrush()?)?;
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetRelativeSizeAdjustment(windows_numerics::Vector2 { x: 1.0, y: 1.0 })?;
        visual.SetBrush(&brush)?;
        target.SetRoot(&visual)?;
        // Moves, resizes, shows and hides the blur together with the panel.
        unsafe { SetWindowSubclass(panel, Some(follow), 1, hwnd.0 as usize) }.ok()?;
        Ok(Self { panel, hwnd, brush, visual, _target: target, _queue: queue })
    }

    /// `strength` is 0.0..=1.0; None turns the blur off.
    pub fn set(&self, strength: Option<f32>) -> Result<()> {
        ON.store(strength.is_some(), Ordering::Relaxed);
        if let Some(s) = strength {
            // Windows hands over the backdrop already blurred, so a lighter blur is that one faded over the
            // sharp view, and only the upper half of the range adds blur of its own.
            self.visual.SetOpacity((s * 2.0).min(1.0))?;
            self.brush.Properties()?.InsertScalar(h!("Blur.Radius"), (s * 2.0 - 1.0).max(0.0) * MAX_RADIUS)?;
        }
        sync(self.panel, self.hwnd);
        Ok(())
    }
}

fn set_attribute(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: u32) -> Result<()> {
    unsafe { DwmSetWindowAttribute(hwnd, attribute, (&raw const value).cast(), size_of_val(&value) as u32) }
}

unsafe extern "system" fn follow(panel: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, blur: usize) -> LRESULT {
    let result = unsafe { DefSubclassProc(panel, msg, wp, lp) };
    if msg == WM_WINDOWPOSCHANGED {
        sync(panel, HWND(blur as *mut _));
    }
    result
}

fn sync(panel: HWND, blur: HWND) {
    unsafe {
        let mut r = RECT::default();
        if !ON.load(Ordering::Relaxed) || !IsWindowVisible(panel).as_bool() || GetWindowRect(panel, &mut r).is_err() {
            let _ = ShowWindow(blur, SW_HIDE);
            return;
        }
        let topmost = |h| GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        if topmost(panel) != topmost(blur) {
            let layer = if topmost(panel) { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(blur, Some(layer), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        let _ = SetWindowPos(blur, Some(panel), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// Describes Direct2D's Gaussian blur to the compositor, which only takes effects as an object like this.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianBlur {
    /// The compositor asks for it several times and crashes unless it gets the same object each time.
    source: CompositionEffectSourceParameter,
}

impl IGraphicsEffectSource_Impl for GaussianBlur_Impl {}

impl IGraphicsEffect_Impl for GaussianBlur_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(h!("Blur").clone())
    }

    fn SetName(&self, _name: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for GaussianBlur_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(GUID::from_u128(0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5)) // CLSID_D2D1GaussianBlur
    }

    fn GetNamedPropertyMapping(&self, name: &PCWSTR, index: *mut u32, mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        if unsafe { name.to_string() }.is_ok_and(|n| n == "Radius") {
            unsafe {
                index.write(0);
                mapping.write(GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT);
            }
            Ok(())
        } else {
            Err(E_INVALIDARG.into())
        }
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match index {
            0 => PropertyValue::CreateSingle(0.0)?, // standard deviation
            1 => PropertyValue::CreateUInt32(1)?,   // D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED
            2 => PropertyValue::CreateUInt32(1)?,   // D2D1_BORDER_MODE_HARD: no fading at the edges
            _ => return Err(E_BOUNDS.into()),
        }
        .cast()
    }

    fn GetSource(&self, _index: u32) -> Result<IGraphicsEffectSource> {
        self.source.cast()
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}
