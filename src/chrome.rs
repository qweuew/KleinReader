//! Native hit-testing for the custom client-side title bar. All operations are on this HWND.
#[cfg(windows)]
mod platform {
 use windows::Win32::Foundation::{HWND,WPARAM,LPARAM,LRESULT,RECT,POINT};
 use windows::Win32::UI::Shell::{SetWindowSubclass,DefSubclassProc,RemoveWindowSubclass};
 use windows::Win32::UI::WindowsAndMessaging::*;
 use windows::Win32::Graphics::Gdi::ScreenToClient;
 use windows::Win32::UI::HiDpi::GetDpiForWindow;
 use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute,DWMWA_BORDER_COLOR,DWMWA_COLOR_NONE,DWMWA_WINDOW_CORNER_PREFERENCE,DWMWCP_ROUND};
 const ID:usize=0x4B4C0005;
 fn hit(x:i32,y:i32,w:i32,h:i32,dpi:u32,max:bool)->Option<i32>{
   let s=dpi.max(96) as f32/96.;let e=(6.*s).round() as i32;
   if !max {let l=x<e;let r=x>=w-e;let t=y<e;let b=y>=h-e;
      if t {return Some(if l{HTTOPLEFT as i32}else if r{HTTOPRIGHT as i32}else{HTTOP as i32});}
      if b {return Some(if l{HTBOTTOMLEFT as i32}else if r{HTBOTTOMRIGHT as i32}else{HTBOTTOM as i32});}
      if l{return Some(HTLEFT as i32);}if r{return Some(HTRIGHT as i32);}
   }
   if y<(crate::ui::theme::TITLE_HEIGHT*s).round() as i32 && x<w-(3.*crate::ui::theme::TITLE_BUTTON_WIDTH*s).round() as i32 {return Some(HTCAPTION as i32);}
   None
 }
 unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,_data:usize)->LRESULT{
   if msg==WM_NCHITTEST {
      let mut rect=RECT::default();let mut pt=POINT{x:(lp.0 as i16) as i32,y:((lp.0>>16) as i16) as i32};
      if unsafe{GetClientRect(hwnd,&mut rect)}.is_ok() && unsafe{ScreenToClient(hwnd,&mut pt)}.as_bool(){
        if let Some(h)=hit(pt.x,pt.y,rect.right,rect.bottom,unsafe{GetDpiForWindow(hwnd)},unsafe{IsZoomed(hwnd)}.as_bool()){return LRESULT(h as isize);}
      }
   }else if msg==WM_NCDESTROY {let _=unsafe{RemoveWindowSubclass(hwnd,Some(proc),ID)};}
   unsafe{DefSubclassProc(hwnd,msg,wp,lp)}
 }
 pub fn show_qa(handle:isize){if handle!=0{let hwnd=HWND(handle as *mut _);let _=unsafe{SetWindowPos(hwnd,Some(HWND_TOPMOST),2270,110,1180,840,SWP_SHOWWINDOW|SWP_NOACTIVATE)};}}
 // Iced/winit supplies the small window icon, but does not supply a
 // separate taskbar icon through its platform settings. Reuse the owned
 // small icon for ICON_BIG; winit keeps that HICON alive for the window.
 pub fn install(handle:isize){if handle!=0{let hwnd=HWND(handle as *mut _);unsafe{
   let small=SendMessageW(hwnd,WM_GETICON,Some(WPARAM(ICON_SMALL as usize)),None);
   let big=SendMessageW(hwnd,WM_GETICON,Some(WPARAM(ICON_BIG as usize)),None);
   if small.0!=0 && big.0==0{let _=SendMessageW(hwnd,WM_SETICON,Some(WPARAM(ICON_BIG as usize)),Some(LPARAM(small.0)));}
   // Windows leaves an undecorated window square unless asked, and the glass
   // rim is drawn for a rounded one. The compositor does the cutting, and
   // does none while the window is maximized. The line it would draw round the
   // edge goes: it would hide the rim. Both fail harmlessly on Windows 10.
   let _=DwmSetWindowAttribute(hwnd,DWMWA_WINDOW_CORNER_PREFERENCE,(&DWMWCP_ROUND.0 as *const i32).cast(),4);
   let _=DwmSetWindowAttribute(hwnd,DWMWA_BORDER_COLOR,(&DWMWA_COLOR_NONE as *const u32).cast(),4);
   let _=SetWindowSubclass(hwnd,Some(proc),ID,0);
 }}}
 #[test] fn title_hit_regions(){assert_eq!(hit(100,15,1180,840,96,false),Some(HTCAPTION as i32));assert_eq!(hit(1150,15,1180,840,96,false),None);assert_eq!(hit(0,0,1180,840,96,false),Some(HTTOPLEFT as i32));assert_eq!(hit(0,0,1180,840,96,true),Some(HTCAPTION as i32));assert_eq!(hit(100,100,1180,840,96,false),None);}
}
#[cfg(windows)] pub use platform::{install,show_qa};
#[cfg(not(windows))] pub fn install(_:isize){}
#[cfg(not(windows))] pub fn show_qa(_:isize){}
