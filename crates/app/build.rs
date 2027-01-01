fn main() {
    println!("cargo::rerun-if-changed=assets");
    #[cfg(windows)]
    if let Err(e) = winresource::WindowsResource::new().set_icon("assets/brainlink.ico").compile() {
        println!("cargo::warning=program icon is missing: {e}");
    }
}
