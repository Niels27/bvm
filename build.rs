fn main() {
    // Embed the app icon; Explorer, the taskbar and shortcuts read it from the exe, the tray loads it by id 1.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("assets/earshot.ico", "1");
        res.compile().expect("embedding the icon resource");
    }
    println!("cargo:rerun-if-changed=assets/earshot.ico");
}
