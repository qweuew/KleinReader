//! Native Windows Desktop Acrylic, confined to this application's HWND.
//! A successful DWM attribute alone is insufficient: the renderer must
//! have a configured DX12 DirectComposition surface with premultiplied alpha.
use crate::ui::theme::Appearance;

#[derive(Debug, Clone)]
pub struct Status {
    pub active: bool,
    pub detail: String,
    pub readback: Option<i32>,
    pub handle: isize,
    pub pending: bool,
}

impl Status {
    fn fallback(detail: impl Into<String>) -> Self {
        Self { active:false,detail:detail.into(),readback:None,handle:0,pending:false }
    }
}

#[cfg(windows)]
mod platform {
    use super::{Appearance,Status};
    use std::mem::size_of;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea,DwmGetWindowAttribute,DwmIsCompositionEnabled,
        DwmSetWindowAttribute,DWMWINDOWATTRIBUTE,DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE,DWMSBT_NONE,
    };
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    use windows::Win32::System::WinRT::{RoInitialize,RoUninitialize,RO_INIT_SINGLETHREADED};
    use windows::UI::ViewManagement::UISettings;

    #[link(name="ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }

    fn build() -> Option<u32> {
        let mut info=OSVERSIONINFOW{dwOSVersionInfoSize:size_of::<OSVERSIONINFOW>() as u32,..Default::default()};
        let ntstatus=unsafe{RtlGetVersion(&mut info)};
        (ntstatus>=0).then_some(info.dwBuildNumber)
    }

    pub fn supports_platform()->Result<(),String> {
        let version=build().ok_or("Windows build query unavailable")?;
        if version<22621 { return Err(format!("System Acrylic requires Windows 11 build 22621 or newer; got {version}")); }
        if !unsafe{DwmIsCompositionEnabled()}.map_err(|err|err.to_string())?.as_bool(){
            return Err("Desktop Window Manager composition disabled".into());
        }
        Ok(())
    }

    pub fn effects_enabled()->Result<bool,String>{
        // Balance only successful apartment initialization. If the current GUI
        // thread already uses the other apartment model, query in its existing one.
        let init=unsafe{RoInitialize(RO_INIT_SINGLETHREADED)}.is_ok();
        let value=UISettings::new().and_then(|settings|settings.AdvancedEffectsEnabled())
            .map_err(|e|e.to_string());
        if init { unsafe{RoUninitialize()}; }
        value
    }

    fn set(hwnd:HWND,attr:DWMWINDOWATTRIBUTE,value:i32)->windows::core::Result<()>{
        unsafe{DwmSetWindowAttribute(hwnd,attr,(&value as *const i32).cast(),size_of::<i32>() as u32)}
    }
    fn read(hwnd:HWND)->windows::core::Result<i32>{
        let mut kind=0i32;
        unsafe{DwmGetWindowAttribute(hwnd,DWMWA_SYSTEMBACKDROP_TYPE,(&mut kind as *mut i32).cast(),size_of::<i32>() as u32)}?;
        Ok(kind)
    }
    fn margins(hwnd:HWND,value:i32)->windows::core::Result<()>{
        let inset=MARGINS{cxLeftWidth:value,cxRightWidth:value,cyTopHeight:value,cyBottomHeight:value};
        unsafe{DwmExtendFrameIntoClientArea(hwnd,&inset)}
    }
    fn clear(hwnd:HWND) {
        let _=set(hwnd,DWMWA_SYSTEMBACKDROP_TYPE,DWMSBT_NONE.0);
        let _=margins(hwnd,0);
    }
    pub fn apply(handle:isize, appearance:Appearance)->Status {
        if handle==0 {return Status::fallback("Missing application HWND");}
        let hwnd=HWND(handle as *mut std::ffi::c_void);
        let dark=matches!(appearance,Appearance::Dark|Appearance::Glass);
        // The frame theme is a per-window attribute, not an OS preference.
        let _=set(hwnd,DWMWA_USE_IMMERSIVE_DARK_MODE,i32::from(dark));
        if appearance!=Appearance::Glass{
            rf_glass::detach(handle); clear(hwnd);
            return Status{active:false,detail:"Native backdrop off".into(),readback:read(hwnd).ok(),handle:0,pending:false};
        }
        if let Err(reason)=supports_platform(){clear(hwnd);return Status::fallback(reason);}
        match effects_enabled(){
            Ok(true)=>{},
            Ok(false)=>{clear(hwnd);return Status::fallback("Windows Transparency effects are disabled");},
            Err(reason)=>{clear(hwnd);return Status::fallback(format!("Transparency preference unavailable: {reason}"));},
        }
        if !iced_wgpu::window::compositor::klein_composed_alpha(){
            clear(hwnd);
            return Status::fallback("DX12 DirectComposition premultiplied-alpha surface unavailable");
        }
        clear(hwnd);
        rf_glass::set_look(rf_glass::LookParams{frost:54.0,tint:83.0,refraction:60.0,saturation:28.0});
        rf_glass::attach(handle,true);
        rf_glass::set_freezable(handle,true);
        rf_glass::shown(handle);
        poll(handle)
    }

    pub fn poll(handle:isize)->Status {
        use rf_glass::GlassState;
        match rf_glass::state(handle){
            GlassState::Running=>Status{active:true,pending:false,handle,readback:None,detail:format!("HyperGlass GPU: {:?}, frames {}",rf_glass::capture_mode(),rf_glass::present_seq(handle))},
            GlassState::Starting=>Status{active:false,pending:true,handle,readback:None,detail:"HyperGlass GPU starting".into()},
            GlassState::Failed(reason)=>{rf_glass::detach(handle);Status::fallback(format!("HyperGlass unavailable: {reason}"))},
            GlassState::Off=>Status::fallback("HyperGlass inactive"),
        }
    }
    /// Which parts of the window are painted opaque, in device pixels: no glass is drawn under them.
    pub fn set_opaque(handle:isize,rects:&[[f32;4]]){if handle!=0{rf_glass::set_opaque(handle,rects);}}
    pub fn detach(handle:isize){if handle!=0{rf_glass::detach(handle);}}
    pub fn set_save_power(on:bool){rf_glass::set_save_power(on);}

    // Query our hidden HWND only. The GetIconInfo bitmaps are owned by this
    // probe; the HICON itself belongs to winit and is not destroyed.
    fn window_icon_dimensions(handle:isize,kind:u32)->Option<(i32,i32)>{
        use windows::Win32::Foundation::WPARAM;
        use windows::Win32::Graphics::Gdi::{BITMAP,DeleteObject,GetObjectW,HGDIOBJ};
        use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo,HICON,ICONINFO,WM_GETICON,SendMessageW};
        unsafe {
            let icon=SendMessageW(HWND(handle as _),WM_GETICON,Some(WPARAM(kind as usize)),None);
            if icon.0==0{return None;}
            let mut info=ICONINFO::default();
            GetIconInfo(HICON(icon.0 as _),&mut info).ok()?;
            let mut bitmap=BITMAP::default();
            let n=GetObjectW(HGDIOBJ(info.hbmColor.0),size_of::<BITMAP>() as i32,Some((&mut bitmap as *mut BITMAP).cast()));
            let _=DeleteObject(HGDIOBJ(info.hbmColor.0));
            let _=DeleteObject(HGDIOBJ(info.hbmMask.0));
            (n>0).then_some((bitmap.bmWidth,bitmap.bmHeight))
        }
    }

    pub fn probe(handle:isize)->(Status,String){
        // Hidden capability probe only: no capture or glass attach is needed.
        let alpha=iced_wgpu::window::compositor::klein_composed_alpha();
        let copy=iced_wgpu::window::compositor::klein_popup_copy_supported();
        let status=Status::fallback("Hidden capability probe");
        let small=window_icon_dimensions(handle,0);
        let big=window_icon_dimensions(handle,1);
        (status,format!("OS build: {:?}\nTransparency preference: {:?}\nDirectComposition alpha: {alpha}\nSurface COPY_SRC: {copy}\nWindow small icon bitmap: {small:?}\nWindow taskbar icon bitmap: {big:?}\nPASS: {}\nNo capture was attached.\n",build(),effects_enabled(),alpha&&copy))
    }

}

#[cfg(windows)]
pub use platform::{apply,supports_platform,probe,poll,detach,set_opaque,set_save_power};

#[cfg(not(windows))]
pub fn supports_platform()->Result<(),String>{Err("Native Windows Desktop Acrylic is unavailable on this platform".into())}
#[cfg(not(windows))]
pub fn apply(_:isize,_:Appearance)->Status{Status::fallback("Native Windows Desktop Acrylic unavailable")}
#[cfg(not(windows))]
pub fn probe(_:isize)->(Status,String){(Status::fallback("Not Windows"),"No native Windows Acrylic backend.\n".into())}


#[cfg(not(windows))]
pub fn poll(_:isize)->Status{Status::fallback("Not Windows")}
#[cfg(not(windows))]
pub fn detach(_:isize){}
#[cfg(not(windows))]
pub fn set_opaque(_:isize,_:&[[f32;4]]){}
#[cfg(not(windows))]
pub fn set_save_power(_:bool){}
