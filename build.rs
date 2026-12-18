//! Incrusta el ícono y los datos de versión en los .exe de Windows.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.set("ProductName", "Aukin DAW");
        resource.set("FileDescription", "Aukin DAW");
        resource.set("CompanyName", "Aukin Labs");
        if let Err(e) = resource.compile() {
            // Sin el SDK de Windows el programa funciona igual, solo sin ícono en el .exe.
            println!("cargo:warning=no se pudo incrustar el ícono: {e}");
        }
    }
}
