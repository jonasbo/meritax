fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("Slint UI compiles");

    println!("cargo:rerun-if-changed=icon/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon("icon/icon.ico")
            // what Task Manager and the startup list show
            .set("FileDescription", "Meritax")
            .set("ProductName", "Meritax")
            .compile()
            .expect("the icon is added to the program");
    }
}
