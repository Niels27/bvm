fn main() {
    // Embed the app icon; Explorer, the taskbar and shortcuts read it from the exe, the tray loads its own variant (id 2).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("assets/bvm.ico", "1");
        // Tray variant: no tile, bars edge to edge, so it matches the size of other tray icons.
        res.set_icon_with_id("assets/tray.ico", "2");
        // Device-switcher tray icon.
        res.set_icon_with_id("assets/switch.ico", "3");
        // What Task Manager and Explorer call the program.
        res.set("FileDescription", "BVM - Better Volume Mixer");
        res.set("ProductName", "BVM - Better Volume Mixer");
        res.compile().expect("embedding the icon resource");
    }
    println!("cargo:rerun-if-changed=assets/bvm.ico");
    println!("cargo:rerun-if-changed=assets/tray.ico");
    println!("cargo:rerun-if-changed=assets/switch.ico");
}
