fn main() {
    // UI markup → Rust. The fluent style gives the stock widgets (scroll bars etc.) WinUI metrics;
    // every PViewer-specific control is a custom component in src/ui/components.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("src/ui/app_window.slint", config).expect("Slint compilation failed");

    // Exe icon, application manifest (PerMonitorV2 DPI, long paths, Common Controls v6), version info.
    embed_resource::compile("assets/windows/pviewer.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Windows resource compilation failed");

    println!("cargo:rerun-if-changed=assets/windows/pviewer.rc");
    println!("cargo:rerun-if-changed=assets/windows/pviewer.manifest");
    println!("cargo:rerun-if-changed=assets/icons/PViewer.ico");
}
