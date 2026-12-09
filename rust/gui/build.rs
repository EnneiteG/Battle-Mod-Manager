fn main() {
    println!("cargo:rerun-if-changed=assets/workshop-droid.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/workshop-droid.ico")
            .set("ProductName", "Battle Mod Manager")
            .set("FileDescription", "Battle Mod Manager")
            .compile()
            .expect("embed the Windows application icon");
    }
}
