//! Puts the icon and the version into the program, for Windows.

fn main() {
    println!("cargo::rerun-if-changed=icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows") {
        let mut about = winresource::WindowsResource::new();
        about.set_icon("icon.ico").set("ProductName", "Drawer").set("FileDescription", "Drawer");
        about.compile().expect("the icon can be put in");
    }
}
