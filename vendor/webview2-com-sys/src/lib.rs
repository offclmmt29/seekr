#[allow(
    non_snake_case,
    non_upper_case_globals,
    non_camel_case_types,
    dead_code,
    clippy::all
)]
pub mod Microsoft {
    pub mod Web {
        pub mod WebView2 {
            pub mod Win32 {
                mod windows_core {
                    macro_rules! link_webview2 {
                        ($library:literal $abi:literal fn $($function:tt)*) => (
                            #[cfg_attr(
                                windows,
                                link(name = "WebView2LoaderStatic", kind = "static")
                            )]
                            #[cfg_attr(
                                any(),
                                link(name = "WebView2Loader.dll")
                            )]
                            extern $abi {
                                pub fn $($function)*;
                            }
                        )
                    }

                    pub(crate) use ::windows_core::*;
                    pub(crate) use link_webview2 as link;
                }

                include!("bindings.rs");
            }
        }
    }
}

pub mod declared_interfaces;

#[cfg(test)]
mod test {
    use windows_core::w;

    use crate::Microsoft::Web::WebView2::Win32::*;

    #[test]
    fn compare_eq() {
        let mut result = 1;
        unsafe { CompareBrowserVersions(w!("1.0.0"), w!("1.0.0"), &mut result) }.unwrap();
        assert_eq!(0, result);
    }

    #[test]
    fn compare_lt() {
        let mut result = 0;
        unsafe { CompareBrowserVersions(w!("1.0.0"), w!("1.0.1"), &mut result) }.unwrap();
        assert_eq!(-1, result);
    }

    #[test]
    fn compare_gt() {
        let mut result = 0;
        unsafe { CompareBrowserVersions(w!("2.0.0"), w!("1.0.1"), &mut result) }.unwrap();
        assert_eq!(1, result);
    }
}

/// Stand-ins for the few MSVC runtime symbols the static WebView2 loader needs,
/// so it links into a MinGW build (no separate WebView2Loader.dll).
#[cfg(all(windows, target_env = "gnu"))]
mod msvc_shim {
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    #[export_name = "__security_cookie"]
    pub static SECURITY_COOKIE: usize = 0x2B99_2DDF_A232;
    #[export_name = "__security_check_cookie"]
    pub extern "C" fn security_check_cookie(c: usize) { if c != SECURITY_COOKIE { std::process::abort() } }

    #[export_name = "_Init_thread_epoch"]
    pub static INIT_EPOCH: AtomicI32 = AtomicI32::new(0);
    static LOCK: AtomicBool = AtomicBool::new(false);
    fn lock() { while LOCK.swap(true, Ordering::Acquire) { std::hint::spin_loop() } }
    fn unlock() { LOCK.store(false, Ordering::Release) }
    #[export_name = "_Init_thread_header"]
    pub unsafe extern "C" fn init_thread_header(guard: *mut i32) {
        let g = &*(guard as *const AtomicI32);
        loop {
            lock();
            let v = g.load(Ordering::Relaxed);
            if v == 0 { g.store(-1, Ordering::Relaxed); unlock(); return; }
            unlock();
            if v != -1 { return; }
        }
    }
    #[export_name = "_Init_thread_footer"]
    pub unsafe extern "C" fn init_thread_footer(guard: *mut i32) {
        lock();
        (&*(guard as *const AtomicI32)).store(INIT_EPOCH.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        unlock();
    }
    #[export_name = "??2@YAPEAX_KAEBUnothrow_t@std@@@Z"]
    pub unsafe extern "C" fn new_nothrow(n: usize, _t: *const u8) -> *mut u8 { extern "C" { fn malloc(n: usize) -> *mut u8; } malloc(n) }
    #[export_name = "??3@YAXPEAX_K@Z"]
    pub unsafe extern "C" fn delete_sized(p: *mut u8, _n: usize) { extern "C" { fn free(p: *mut u8); } free(p) }
    #[export_name = "?nothrow@std@@3Unothrow_t@1@B"]
    pub static NOTHROW: u8 = 0;
}
