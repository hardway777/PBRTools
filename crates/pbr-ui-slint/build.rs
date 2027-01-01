fn main() {
    slint_build::compile("ui/pbr.slint").expect("Slint UI failed to compile");

    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "PBR Tools");
        res.set("FileDescription", "PBR Tools — универсальная программа для работы с текстурами");
        res.set("OriginalFilename", "pbr-tools.exe");
        if let Err(e) = res.compile() {
            // Icon embedding is nice to have; do not fail the whole build if
            // the Windows resource compiler is unavailable.
            println!("cargo:warning=Could not compile Windows resources (icon): {e}");
        }
    }
}
