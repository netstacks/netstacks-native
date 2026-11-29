fn main() {
    // Style is a compile-time choice; "fluent" is the default for 1.19 but we pin it explicitly.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint compile");
}
