fn main() {
    println!("cargo:rerun-if-changed=assets/luna.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        #[cfg(windows)]
        {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/luna.ico");
            if let Err(e) = res.compile() {
                println!("cargo:warning=falha ao embutir icone Windows: {e}");
            }
        }
    }
}
